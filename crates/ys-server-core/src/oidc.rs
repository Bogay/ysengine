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
//! The signature is not checked here (`"signed" false`). That is allowed
//! for a token the server got straight from the provider's token endpoint
//! over TLS (3.1.3.7, step 6), which is how the auth package gets them;
//! never pass a token a browser or a game handed over.

use crate::auth::LEEWAY;
use crate::crypto::same;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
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

/// A JWS's header and claims (both JSON objects), as sent.
pub struct Parts {
    pub header: Value,
    pub claims: Value,
}

/// Split and decode a compact JWS, without looking at its signature.
pub fn parts(token: &str) -> Result<Parts, String> {
    if token.len() > MAX_TOKEN {
        return Err(format!("the ID token is over {} KB", MAX_TOKEN / 1024));
    }
    let mut it = token.trim().split('.');
    let (Some(h), Some(c), Some(_), None) = (it.next(), it.next(), it.next(), it.next()) else {
        return Err("the ID token is not a JWT".into());
    };
    let json_of = |part: &str| -> Result<Value, String> {
        let bytes = B64.decode(part).map_err(|_| "the ID token is not a JWT".to_string())?;
        let v = crate::load::load::<crate::load::Json>(&bytes).map(|j| j.0).map_err(|_| "the ID token is not a JWT".to_string())?;
        if v.is_object() { Ok(v) } else { Err("the ID token is not a JWT".into()) }
    };
    Ok(Parts { header: json_of(h)?, claims: json_of(c)? })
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
    let Parts { header, claims } = match parts(&token) {
        Ok(p) => p,
        Err(e) => return failed(e),
    };
    let alg = header.get("alg").and_then(Value::as_str).unwrap_or("");
    if alg.is_empty() || alg.eq_ignore_ascii_case("none") {
        return failed("the ID token is not signed");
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
    json!({"ok": true, "claims": claims, "alg": alg, "signed": false})
}
