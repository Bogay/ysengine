//! The password asks, done by the host (slow on purpose: never in YS):
//!
//! - `{"password-hash" {"password" pw}}`: `{"ok" true "hash" phc}`, a PHC
//!   string in the target's own format: argon2id natively (OWASP's minimum,
//!   m=19456 KiB, t=2, p=1), PBKDF2-SHA256 on Workers (WebCrypto, which
//!   allows at most 100,000 iterations).
//! - `{"password-check" {"password" pw "hash" phc}}`: `{"ok" true "match"
//!   bool "rehash" bool}`. Either format is checked on either target;
//!   `rehash` is true when the hash isn't in the target's own format or is
//!   cheaper than its cost, so apps hash again on a good sign-in. A nil hash
//!   is checked against a fixed dummy (match false), so an unknown name costs
//!   the same time as a known one.
//!
//! Passwords are NFC-normalized first; a new one is 8 characters or more,
//! any is at most 256 bytes. Neither the text nor the hash is ever logged.

use crate::load::{load, PasswordAlg, PasswordHash};
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use unicode_normalization::UnicodeNormalization;

/// The format a target makes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Own {
    Argon2id,
    Pbkdf2,
}

/// How costly the hashes a target makes are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cost {
    pub argon2_m: u32,
    pub argon2_t: u32,
    pub pbkdf2_i: u32,
}

/// OWASP's password storage minimums (argon2id), and the most PBKDF2
/// iterations Workers' WebCrypto runs.
pub const COST: Cost = Cost { argon2_m: 19_456, argon2_t: 2, pbkdf2_i: 100_000 };
/// `gay-server test --db`: fast, never for real passwords.
pub const TEST_COST: Cost = Cost { argon2_m: 64, argon2_t: 1, pbkdf2_i: 1_000 };

pub const MIN_CHARS: usize = 8;
pub const MAX_BYTES: usize = 256;

fn failed(msg: impl std::fmt::Display) -> Value {
    json!({"ok": false, "error": msg.to_string()})
}

/// The password of an ask, NFC; `new`: one being set (a minimum length).
pub fn password_of(body: &Value, new: bool) -> Result<String, String> {
    let Some(pw) = body.get("password").and_then(Value::as_str) else { return Err("wants {\"password\" text}".into()) };
    let pw: String = pw.nfc().collect();
    if pw.len() > MAX_BYTES {
        return Err(format!("a password is at most {MAX_BYTES} bytes"));
    }
    if new && pw.chars().count() < MIN_CHARS {
        return Err(format!("a password is at least {MIN_CHARS} characters"));
    }
    Ok(pw)
}

/// PBKDF2-HMAC-SHA256, 32 bytes.
pub fn pbkdf2(pw: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mac = Hmac::<Sha256>::new_from_slice(pw).expect("HMAC takes any key length");
    let mut m = mac.clone();
    m.update(salt);
    m.update(&1u32.to_be_bytes());
    let mut u: [u8; 32] = m.finalize().into_bytes().into();
    let mut out = u;
    for _ in 1..iterations {
        let mut m = mac.clone();
        m.update(&u);
        u = m.finalize().into_bytes().into();
        for (o, x) in out.iter_mut().zip(u) {
            *o ^= x;
        }
    }
    out
}

/// argon2id of the password with these parameters, `len` bytes.
pub fn argon2id(pw: &[u8], salt: &[u8], m: u32, t: u32, p: u32, len: usize) -> Result<Vec<u8>, String> {
    let params = argon2::Params::new(m, t, p, Some(len)).map_err(|e| e.to_string())?;
    let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = vec![0u8; len];
    a.hash_password_into(pw, salt, &mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// A new hash in the target's format, with a 16-byte salt from `fill`.
/// On Workers the PBKDF2 itself runs in WebCrypto ([`pbkdf2_hash`] builds it).
pub fn hash(pw: &str, cost: Cost, fill: impl FnOnce(&mut [u8]) -> Result<(), String>) -> Result<PasswordHash, String> {
    let mut salt = vec![0u8; 16];
    fill(&mut salt)?;
    let hash = argon2id(pw.as_bytes(), &salt, cost.argon2_m, cost.argon2_t, 1, 32)?;
    Ok(PasswordHash { alg: PasswordAlg::Argon2id { m: cost.argon2_m, t: cost.argon2_t, p: 1 }, salt, hash })
}

/// A PBKDF2 hash from its derived bytes.
pub fn pbkdf2_hash(salt: Vec<u8>, i: u32, derived: Vec<u8>) -> PasswordHash {
    PasswordHash { alg: PasswordAlg::Pbkdf2Sha256 { i }, salt, hash: derived }
}

/// What `password-check` compares against when the account has no hash.
pub fn dummy(own: Own, cost: Cost) -> PasswordHash {
    let alg = match own {
        Own::Argon2id => PasswordAlg::Argon2id { m: cost.argon2_m, t: cost.argon2_t, p: 1 },
        Own::Pbkdf2 => PasswordAlg::Pbkdf2Sha256 { i: cost.pbkdf2_i },
    };
    PasswordHash { alg, salt: b"gay-server dummy".to_vec(), hash: vec![0; 32] }
}

/// The stored hash of a check ask: parsed, the dummy for nil.
pub fn stored(body: &Value, own: Own, cost: Cost) -> Result<(PasswordHash, bool), String> {
    match body.get("hash") {
        None | Some(Value::Null) => Ok((dummy(own, cost), true)),
        Some(Value::String(t)) => load::<PasswordHash>(t.as_str()).map(|h| (h, false)).map_err(|e| e.0),
        Some(other) => Err(format!("hash is text or nil, not {other}")),
    }
}

/// Should a good sign-in hash the password again?
pub fn rehash(h: &PasswordHash, own: Own, cost: Cost) -> bool {
    match (h.alg, own) {
        (PasswordAlg::Argon2id { m, t, .. }, Own::Argon2id) => m < cost.argon2_m || t < cost.argon2_t,
        (PasswordAlg::Pbkdf2Sha256 { i }, Own::Pbkdf2) => i < cost.pbkdf2_i,
        _ => true,
    }
}

/// The check's answer, once `derived` is the password's hash with the
/// stored parameters.
pub fn checked(h: &PasswordHash, derived: &[u8], is_dummy: bool, own: Own, cost: Cost) -> Value {
    let matches = crate::crypto::same(derived, &h.hash) && !is_dummy;
    json!({"ok": true, "match": matches, "rehash": matches && rehash(h, own, cost)})
}

/// The password's hash with the stored hash's parameters.
pub fn derive(pw: &str, h: &PasswordHash) -> Result<Vec<u8>, String> {
    match h.alg {
        PasswordAlg::Argon2id { m, t, p } => argon2id(pw.as_bytes(), &h.salt, m, t, p, h.hash.len()),
        PasswordAlg::Pbkdf2Sha256 { i } => {
            let d = pbkdf2(pw.as_bytes(), &h.salt, i);
            // A stored PBKDF2 hash is 32 bytes; another length never matches.
            Ok(if h.hash.len() == 32 { d.to_vec() } else { Vec::new() })
        }
    }
}

/// Do a password ask entirely here (natively, and in tests); None for
/// another kind.
pub fn perform(effect: &Value, own: Own, cost: Cost, fill: impl FnOnce(&mut [u8]) -> Result<(), String>) -> Option<Value> {
    let m = effect.as_object()?;
    let (kind, body) = m.iter().next()?;
    Some(match kind.as_str() {
        "password-hash" => match password_of(body, true) {
            Err(e) => failed(format!("password-hash: {e}")),
            Ok(pw) => {
                let h = match own {
                    Own::Argon2id => hash(&pw, cost, fill),
                    Own::Pbkdf2 => {
                        let mut salt = vec![0u8; 16];
                        fill(&mut salt).map(|()| {
                            let d = pbkdf2(pw.as_bytes(), &salt, cost.pbkdf2_i);
                            pbkdf2_hash(salt, cost.pbkdf2_i, d.to_vec())
                        })
                    }
                };
                match h {
                    Ok(h) => json!({"ok": true, "hash": h.to_phc()}),
                    Err(e) => failed(format!("password-hash: {e}")),
                }
            }
        },
        "password-check" => {
            let r = password_of(body, false).and_then(|pw| {
                let (h, is_dummy) = stored(body, own, cost)?;
                let d = derive(&pw, &h)?;
                Ok(checked(&h, &d, is_dummy, own, cost))
            });
            r.unwrap_or_else(|e| failed(format!("password-check: {e}")))
        }
        _ => return None,
    })
}

/// Is this a password ask?
pub fn is_password(effect: &Value) -> bool {
    effect.as_object().and_then(|m| m.keys().next()).is_some_and(|k| k == "password-hash" || k == "password-check")
}
