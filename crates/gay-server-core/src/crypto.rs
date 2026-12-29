//! Crypto asks, done in Rust so YS never handles a secret in a way that
//! leaks it through timing:
//!
//! - `{"hash" {"alg" "sha256" "text" t}}`: hex digest (`"out" "base64url"`:
//!   unpadded base64url, as a PKCE code challenge is).
//! - `{"hmac" {"alg" "sha256" "key" k "text" t}}`: hex digest (or `"out"` as hash).
//! - `{"same" [a b]}`: true or false, in time that doesn't depend on where
//!   they differ.
//! - `{"random" {"bytes" n}}`: n random bytes as hex (at most 1024). The
//!   host does this one, with its own source of randomness ([`random`]).
//! - `{"jwt" {"keys" text "token" t "issuer" i "audience" a "now" secs}}`:
//!   checks a login token as the relay does (crates/gay-formats/src/auth.rs): `{"ok" true
//!   "account" {"id" .. "name" ..}}`, or `{"ok" false "error" why}` (with
//!   `"keys" false` when the keys themselves can't be used).
//! - `{"sign-jwt" {"key" text "claims" {..}}}`: a token signed with an
//!   `hs256:` or `ed25519-secret:` key, or with a PEM RSA key ([`rs256`]):
//!   `{"ok" true "token" t}`.
//! - `{"id-token" {..}}`: an OpenID Connect ID token's claims, checked
//!   ([`crate::oidc`]).
//! - `{"passkey-made" {..}}`, `{"passkey-check" {..}}`: a passkey made and
//!   used in a browser ([`crate::passkey`]).
//! - `{"upload-url" {..}}`: a signed URL to put a file in a bucket ([`crate::presign`]).
//! - `{"did-signed" {"did-document" doc "did" did "key" key-id "message" t
//!   "sig" b64url}}`: does the Ed25519 signature `sig` sign `t` with the key
//!   `key-id` that `did`'s DID document lists for signing? `{"ok" true
//!   "multibase" key}` or `{"ok" false "error" why}` (a package registry's
//!   signed yanks).

use crate::auth::{issue, parse_keys, Verifier};
use crate::rs256;
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn failed(msg: impl std::fmt::Display) -> Value {
    json!({"ok": false, "error": msg.to_string()})
}

/// The SHA-256 of `b`, as lowercase hex (how uploads and blobs name theirs):
/// the same as a package index lists each file's.
pub use gay_formats::package::sha256_hex;

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn text_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// A digest as the ask's `"out"` says: hex (the default) or base64url.
fn out(body: &Value, digest: &[u8]) -> Value {
    match body.get("out").and_then(Value::as_str) {
        None | Some("hex") => json!(hex(digest)),
        Some("base64url") => {
            use base64::Engine;
            json!(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest))
        }
        Some(other) => failed(format!("out is \"hex\" or \"base64url\", not {other:?}")),
    }
}

/// Constant-time equality of two byte strings (the length still shows).
pub fn same(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= (a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0)) as usize;
    }
    diff == 0
}

/// The random ask, with the host's source of randomness filling the bytes.
pub fn random(body: &Value, fill: impl FnOnce(&mut [u8]) -> Result<(), String>) -> Value {
    let n = body.get("bytes").and_then(Value::as_u64).unwrap_or(16);
    if n == 0 || n > 1024 {
        return failed("random: 1 to 1024 bytes");
    }
    let mut buf = vec![0u8; n as usize];
    match fill(&mut buf) {
        Ok(()) => json!(hex(&buf)),
        Err(e) => failed(format!("random: {e}")),
    }
}

/// Do a crypto ask; None for any other kind (random included: see [`random`]). `now_ms` is the request's.
pub fn perform(effect: &Value, now_ms: u64) -> Option<Value> {
    let m = effect.as_object()?;
    let (kind, body) = m.iter().next()?;
    let alg_ok = |b: &Value| matches!(b.get("alg").and_then(Value::as_str), None | Some("sha256"));
    Some(match kind.as_str() {
        "hash" => {
            if !alg_ok(body) {
                return Some(failed("hash: only sha256"));
            }
            out(body, &Sha256::digest(text_of(body.get("text")).as_bytes()))
        }
        "hmac" => {
            if !alg_ok(body) {
                return Some(failed("hmac: only sha256"));
            }
            let mut mac = Hmac::<Sha256>::new_from_slice(text_of(body.get("key")).as_bytes()).expect("HMAC takes any key length");
            mac.update(text_of(body.get("text")).as_bytes());
            out(body, &mac.finalize().into_bytes())
        }
        "same" => match body.as_array().map(Vec::as_slice) {
            Some([a, b]) => json!(same(text_of(Some(a)).as_bytes(), text_of(Some(b)).as_bytes())),
            _ => failed("same wants [a b]"),
        },
        "jwt" => {
            let keys = text_of(body.get("keys"));
            let opt = |k: &str| Some(text_of(body.get(k))).filter(|s| !s.trim().is_empty());
            let v = match Verifier::new(&keys, opt("issuer"), opt("audience")) {
                Ok(v) => v,
                Err(e) => return Some(json!({"ok": false, "keys": false, "error": e.to_string()})),
            };
            let token = text_of(body.get("token"));
            if token.trim().is_empty() {
                return Some(json!({"ok": false, "token": false, "error": "no login token"}));
            }
            let now = body.get("now").and_then(Value::as_u64).unwrap_or(now_ms / 1000);
            match v.verify(&token, now) {
                Ok(a) => json!({"ok": true, "account": a}),
                Err(e) => failed(e),
            }
        }
        "sign-jwt" => {
            let key = text_of(body.get("key"));
            if rs256::is_pem(&key) {
                return Some(match rs256::sign_jwt(&key, body.get("claims").unwrap_or(&Value::Null)) {
                    Ok(t) => json!({"ok": true, "token": t}),
                    Err(e) => failed(e),
                });
            }
            let key = match parse_keys(&key) {
                Ok(mut k) if k.len() == 1 => k.remove(0),
                Ok(_) => return Some(failed("sign-jwt wants one key")),
                Err(e) => return Some(failed(e)),
            };
            match issue(&key, body.get("claims").unwrap_or(&Value::Null)) {
                Ok(t) => json!({"ok": true, "token": t}),
                Err(e) => failed(e),
            }
        }
        "id-token" => crate::oidc::check(body, now_ms),
        "upload-url" => crate::presign::perform(body, now_ms),
        "did-signed" => {
            use base64::Engine;
            let t = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("");
            let Some(doc) = body.get("did-document").filter(|d| d.is_object()) else { return Some(failed("did-signed wants a did-document")) };
            let Ok(sig) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(t("sig").trim_end_matches('=')) else { return Some(failed("did-signed: sig is not base64url")) };
            match crate::package::verify_did_signed(doc, t("did"), t("key"), t("message").as_bytes(), &sig) {
                Ok(mb) => json!({"ok": true, "multibase": mb}),
                Err(e) => failed(format!("the signature: {e}")),
            }
        }
        k => return crate::passkey::perform(k, body),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn did_signed_checks_a_signature_against_a_did_document() {
        use base64::Engine;
        use ed25519_dalek::Signer;
        let key = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let doc = crate::package::did_document("example.org", &key.verifying_key().to_bytes());
        let msg = crate::package::yank_message("example.org/trail", "1.0.0", true, 1_000);
        let sig = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key.sign(&msg).to_bytes());
        let ask = |message: &str, sig: &str| {
            perform(&json!({"did-signed": {"did-document": doc, "did": "did:web:example.org", "key": "did:web:example.org#gay-1", "message": message, "sig": sig}}), 0).unwrap()
        };
        let good = std::str::from_utf8(&msg).unwrap();
        assert_eq!(ask(good, &sig)["ok"], true);
        assert_eq!(ask(&good.replace("true", "false"), &sig)["ok"], false, "another message");
        assert_eq!(ask(good, "AAAA")["ok"], false, "not a signature");
    }

    #[test]
    fn hashes_and_compares() {
        assert_eq!(
            perform(&json!({"hash": {"text": "abc"}}), 0).unwrap(),
            json!("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(
            perform(&json!({"hmac": {"key": "key", "text": "The quick brown fox jumps over the lazy dog"}}), 0).unwrap(),
            json!("f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8")
        );
        assert_eq!(perform(&json!({"same": ["abc", "abc"]}), 0).unwrap(), json!(true));
        assert_eq!(perform(&json!({"same": ["abc", "abd"]}), 0).unwrap(), json!(false));
        assert_eq!(perform(&json!({"same": ["abc", "ab"]}), 0).unwrap(), json!(false));
        assert_eq!(random(&json!({"bytes": 8}), |b| { b.fill(7); Ok(()) }), json!("0707070707070707"));
        assert!(perform(&json!({"random": {"bytes": 8}}), 0).is_none());
        assert!(perform(&json!({"sql": "x"}), 0).is_none());
    }

    #[test]
    fn tokens() {
        let key = "hs256:0123456789abcdef0123456789abcdef";
        let t = perform(&json!({"sign-jwt": {"key": key, "claims": {"sub": "github:1", "name": "Ann", "exp": 2000}}}), 0).unwrap();
        let token = t["token"].as_str().unwrap();
        let ok = perform(&json!({"jwt": {"keys": key, "token": token, "now": 1000}}), 0).unwrap();
        assert_eq!(ok["account"], json!({"id": "github:1", "name": "Ann"}));
        let late = perform(&json!({"jwt": {"keys": key, "token": token}}), 3_000_000).unwrap();
        assert!(late["error"].as_str().unwrap().contains("expired"), "{late}");
        assert_eq!(perform(&json!({"jwt": {"keys": "nope", "token": token}}), 0).unwrap()["keys"], json!(false));
        assert_eq!(perform(&json!({"jwt": {"keys": key, "token": ""}}), 0).unwrap()["token"], json!(false));
        assert_eq!(perform(&json!({"jwt": {"keys": key, "token": "abc"}}), 0).unwrap()["ok"], json!(false));
    }
}
