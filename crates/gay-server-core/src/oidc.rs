//! The `id-token` ask: an OpenID Connect ID token's claims, checked as the
//! spec's ID token validation says (OpenID Connect Core 1.0, 3.1.3.7):
//!
//! `{"id-token" {"token" t "issuer" iss "audience" client-id "nonce" n
//! "now" secs}}` answers `{"ok" true "claims" {..} "alg" a "signed" false}`,
//! or `{"ok" false "error" why}`.
//!
//! Checked: the token is a JWS (three base64url parts, JSON header and
//! claims, an `alg` other than `none`); `iss` is the issuer; `aud` is the
//! client id or a list holding it, and a list of several names the client
//! in `azp`; `exp` is still ahead and `iat` is there (60 s of leeway, as
//! login tokens get); `nonce` is the one sent (compared in constant time);
//! `sub` is there, 255 characters at most.
//!
//! With `"jwks"` (the provider's JWK Set, from its `jwks_uri`) the
//! signature is checked too (`"signed" true`): RS256, ES256 or EdDSA
//! (Ed25519), against the key the header's `kid` names, or every key of the
//! right type when it names none. Without it the signature is not checked
//! (`"signed" false`). That is allowed for a token the server got straight
//! from the provider's token endpoint over TLS (3.1.3.7, step 6), which is
//! how the auth plugin gets them; never pass a token a browser or a game
//! handed over without keys.

use crate::auth::LEEWAY;
use crate::crypto::same;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use crate::load::{load, JwkKey, Jwks};
use serde_json::{json, Value};

/// Longest `sub` OpenID Connect allows (ASCII characters).
const MAX_SUB: usize = 255;

/// Longest ID token taken (a provider's are a few KB).
const MAX_TOKEN: usize = 16 * 1024;

fn failed(msg: impl std::fmt::Display) -> Value {
    json!({"ok": false, "error": msg.to_string()})
}

fn text(body: &Value, k: &str) -> String {
    match body.get(k) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// A JWS's header and claims (both JSON objects), as sent, and what its
/// signature covers.
pub struct Parts {
    pub header: Value,
    pub claims: Value,
    pub signed: Vec<u8>,
    pub signature: Vec<u8>,
}

/// Split and decode a compact JWS, without looking at its signature.
pub fn parts(token: &str) -> Result<Parts, String> {
    if token.len() > MAX_TOKEN {
        return Err(format!("the ID token is over {} KB", MAX_TOKEN / 1024));
    }
    let mut it = token.trim().split('.');
    let (Some(h), Some(c), Some(sig), None) = (it.next(), it.next(), it.next(), it.next()) else {
        return Err("the ID token is not a JWT".into());
    };
    let json_of = |part: &str| -> Result<Value, String> {
        let bytes = B64.decode(part).map_err(|_| "the ID token is not a JWT".to_string())?;
        let v = crate::load::load::<crate::load::Json>(&bytes).map(|j| j.0).map_err(|_| "the ID token is not a JWT".to_string())?;
        if v.is_object() { Ok(v) } else { Err("the ID token is not a JWT".into()) }
    };
    let signature = B64.decode(sig).map_err(|_| "the ID token is not a JWT".to_string())?;
    Ok(Parts { header: json_of(h)?, claims: json_of(c)?, signed: format!("{h}.{c}").into_bytes(), signature })
}

/// Is `sig` over `signed` made by one of `keys` with `alg`? The key `kid`
/// names, or every key when it names none; a key that says its own `alg`
/// is only used for that one.
pub fn verify(alg: &str, kid: Option<&str>, signed: &[u8], sig: &[u8], keys: &Jwks) -> Result<(), String> {
    use signature_check::*;
    if !matches!(alg, "RS256" | "ES256" | "EdDSA") {
        return Err(format!("the ID token is signed with {alg}; RS256, ES256 and EdDSA are checked"));
    }
    let mut named = keys.0.iter().filter(|k| kid.is_none() || k.kid.as_deref() == kid).peekable();
    if named.peek().is_none() {
        return Err(format!("the provider has no key {:?}", kid.unwrap_or("")));
    }
    let ok = named.filter(|k| k.alg.as_deref().is_none_or(|a| a == alg)).any(|k| match (&k.key, alg) {
        (JwkKey::Rsa { n, e }, "RS256") => rs256(n, e, signed, sig),
        (JwkKey::P256 { x, y }, "ES256") => es256(x, y, signed, sig),
        (JwkKey::Ed25519 { x }, "EdDSA") => eddsa(x, signed, sig),
        _ => false,
    });
    if ok { Ok(()) } else { Err("the ID token's signature is not the provider's".into()) }
}

pub(crate) mod signature_check {
    pub fn rs256(n: &[u8], e: &[u8], signed: &[u8], sig: &[u8]) -> bool {
        use rsa::signature::Verifier;
        let Ok(key) = rsa::RsaPublicKey::new(rsa::BigUint::from_bytes_be(n), rsa::BigUint::from_bytes_be(e)) else { return false };
        let Ok(sig) = rsa::pkcs1v15::Signature::try_from(sig) else { return false };
        rsa::pkcs1v15::VerifyingKey::<sha2::Sha256>::new(key).verify(signed, &sig).is_ok()
    }

    /// With r || s, 64 bytes, as JOSE sends a signature.
    pub fn es256(x: &[u8; 32], y: &[u8; 32], signed: &[u8], sig: &[u8]) -> bool {
        p256::ecdsa::Signature::from_slice(sig).is_ok_and(|s| p256_signed(x, y, signed, &s))
    }

    /// With the signature in DER, as a passkey sends it.
    pub fn es256_der(x: &[u8; 32], y: &[u8; 32], signed: &[u8], sig: &[u8]) -> bool {
        p256::ecdsa::Signature::from_der(sig).is_ok_and(|s| p256_signed(x, y, signed, &s))
    }

    fn p256_signed(x: &[u8; 32], y: &[u8; 32], signed: &[u8], sig: &p256::ecdsa::Signature) -> bool {
        use p256::ecdsa::signature::Verifier;
        let point = p256::EncodedPoint::from_affine_coordinates(x.into(), y.into(), false);
        p256::ecdsa::VerifyingKey::from_encoded_point(&point).is_ok_and(|key| key.verify(signed, sig).is_ok())
    }

    pub fn eddsa(x: &[u8; 32], signed: &[u8], sig: &[u8]) -> bool {
        let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(x) else { return false };
        let Ok(sig) = ed25519_dalek::Signature::from_slice(sig) else { return false };
        key.verify_strict(signed, &sig).is_ok()
    }
}

/// The `id-token` ask's answer. `now_ms` is the request's time.
pub fn check(body: &Value, now_ms: u64) -> Value {
    let token = text(body, "token");
    let issuer = text(body, "issuer");
    let audience = text(body, "audience");
    if token.is_empty() {
        return failed("no ID token");
    }
    if issuer.is_empty() || audience.is_empty() {
        return failed("id-token wants the issuer and the audience (the client id)");
    }
    let Parts { header, claims, signed, signature } = match parts(&token) {
        Ok(p) => p,
        Err(e) => return failed(e),
    };
    let alg = header.get("alg").and_then(Value::as_str).unwrap_or("");
    if alg.is_empty() || alg.eq_ignore_ascii_case("none") {
        return failed("the ID token is not signed");
    }
    let keys = match body.get("jwks") {
        None | Some(Value::Null) => None,
        Some(v) => match load::<Jwks>(&v.to_string()) {
            Ok(k) => Some(k),
            Err(e) => return failed(format!("the provider's keys: {}", e.0)),
        },
    };
    if let Some(keys) = &keys {
        let kid = header.get("kid").and_then(Value::as_str);
        if let Err(e) = verify(alg, kid, &signed, &signature, keys) {
            return json!({"ok": false, "error": e, "keys": false});
        }
    }
    let now = body.get("now").and_then(Value::as_u64).unwrap_or(now_ms / 1000) as f64;
    let num = |k: &str| claims.get(k).and_then(Value::as_f64);
    let s = |k: &str| claims.get(k).and_then(Value::as_str);
    if s("iss") != Some(issuer.as_str()) {
        return failed(format!("the ID token's issuer is not {issuer}"));
    }
    let aud_ok = match claims.get("aud") {
        Some(Value::String(a)) => *a == audience,
        Some(Value::Array(list)) => {
            list.iter().any(|a| a.as_str() == Some(audience.as_str())) && (list.len() == 1 || s("azp") == Some(audience.as_str()))
        }
        _ => false,
    };
    if !aud_ok {
        return failed("the ID token is for another client");
    }
    if let Some(azp) = s("azp")
        && azp != audience {
        return failed("the ID token is for another client");
    }
    match num("exp") {
        Some(exp) if exp + LEEWAY as f64 > now => {}
        Some(_) => return failed("the ID token has expired"),
        None => return failed("the ID token has no expiry"),
    }
    if num("iat").is_none() {
        return failed("the ID token has no issue time");
    }
    if num("nbf").is_some_and(|nbf| nbf > now + LEEWAY as f64) {
        return failed("the ID token is not valid yet");
    }
    let nonce = text(body, "nonce");
    if !nonce.is_empty() && !same(s("nonce").unwrap_or("").as_bytes(), nonce.as_bytes()) {
        return failed("the ID token's nonce is not this sign-in's");
    }
    match s("sub") {
        Some(sub) if !sub.is_empty() && sub.len() <= MAX_SUB && !sub.chars().any(char::is_control) => {}
        _ => return failed("the ID token names no user"),
    }
    json!({"ok": true, "claims": claims, "alg": alg, "signed": keys.is_some()})
}
