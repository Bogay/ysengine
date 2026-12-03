//! Player accounts: signed login tokens (JWTs) that a relay checks.
//!
//! A relay with accounts stays stateless about them: it only holds the keys
//! that login tokens are signed with. A token says who the player is (`sub`,
//! the account id, and `name`, what other players see) and until when it is
//! good (`exp`). Whoever holds a signing key can issue tokens: today that is
//! `gay-engine token` (for testing and self-hosted relays); later a login
//! service (GitHub OAuth, say) that signs in a player and hands them a token.
//! The relay does not care which: any issuer whose key it trusts will do, so
//! a login provider plugs in without touching the relay.
//!
//! Like src/relay.rs, this file is shared with the Cloudflare Worker relay
//! (relay/cloudflare includes it with `#[path]`), so it does no I/O and reads
//! no clock: callers pass the time in.
//!
//! Keys are written as text, one or more separated by commas or whitespace:
//!
//! - `hs256:<secret>`: an HMAC-SHA256 shared secret (at least 32 characters).
//!   The same text signs and checks, so the relay and the issuer share it.
//! - `ed25519:<public key>`: an Ed25519 public key (32 bytes, base64url).
//!   It only checks tokens; the issuer keeps the secret half.
//! - `ed25519-secret:<seed>`: an Ed25519 secret key (32 bytes, base64url).
//!   It signs, and checks too.
//!
//! `gay-engine token keygen` makes either kind.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;

/// How far the relay's clock may be off from the issuer's, in seconds.
pub const LEEWAY: u64 = 60;
/// The longest account id and display name the relay passes on (in
/// characters); longer ones are refused (ids) or cut (names).
pub const MAX_ID: usize = 128;
pub const MAX_NAME: usize = 32;

/// Who a player is: their account id (the token's `sub`, unique for the
/// issuer, such as `github:16890663`) and the name other players see.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub id: String,
    pub name: String,
}

impl Account {
    /// As it goes on the wire and to the game: `{id, name}`.
    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "name": self.name})
    }

    #[allow(dead_code)]
    pub fn from_json(v: &Value) -> Option<Account> {
        Some(Account {
            id: v.get("id")?.as_str()?.into(),
            name: v.get("name")?.as_str()?.into(),
        })
    }
}

/// Why a key or key list could not be read, or a key could not sign.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("a key looks like hs256:<secret> or ed25519:<public key>")]
    Shape,
    #[error(
        "an hs256 secret must be at least 32 characters (gay-engine token keygen --hs256 makes one)"
    )]
    ShortSecret,
    #[error("{0} is not base64url")]
    NotBase64(&'static str),
    #[error("{0} must be 32 bytes")]
    Not32Bytes(&'static str),
    #[error("not a valid ed25519 public key")]
    BadPublicKey,
    #[error("unknown key kind {0:?} (use hs256, ed25519 or ed25519-secret)")]
    UnknownKind(String),
    #[error("no keys given")]
    NoKeys,
    #[error("an ed25519 public key cannot sign; use the ed25519-secret key")]
    CannotSign,
}

/// Why a login token was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    #[error("the login token is not a JWT")]
    NotJwt,
    #[error("the login token's signature is not from a key this relay trusts ({alg})")]
    UntrustedSignature { alg: String },
    #[error("the login token has no expiry (exp)")]
    NoExpiry,
    #[error("the login token has expired; sign in again")]
    Expired,
    #[error("the login token is not valid yet (nbf); check the clock")]
    NotYetValid,
    #[error("the login token is not from {0:?} (iss)")]
    WrongIssuer(String),
    #[error("the login token is not for {0:?} (aud)")]
    WrongAudience(String),
    #[error("the login token names no account (sub)")]
    NoAccount,
    #[error("the login token's account id (sub) is too long or has control characters")]
    BadAccount,
}

/// One key, from its text form (see the top of this file).
#[derive(Clone)]
pub enum Key {
    Hs256(Vec<u8>),
    Ed25519(VerifyingKey),
    Ed25519Secret(SigningKey),
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print a secret.
        f.write_str(match self {
            Key::Hs256(_) => "Key::Hs256(..)",
            Key::Ed25519(_) => "Key::Ed25519(..)",
            Key::Ed25519Secret(_) => "Key::Ed25519Secret(..)",
        })
    }
}

impl Key {
    pub fn parse(text: &str) -> Result<Key, KeyError> {
        let text = text.trim();
        let (kind, body) = text.split_once(':').ok_or(KeyError::Shape)?;
        let bytes32 = |what: &'static str| -> Result<[u8; 32], KeyError> {
            let b = B64
                .decode(body.trim_end_matches('='))
                .map_err(|_| KeyError::NotBase64(what))?;
            b.try_into().map_err(|_| KeyError::Not32Bytes(what))
        };
        match kind.to_ascii_lowercase().as_str() {
            "hs256" if body.len() >= 32 => Ok(Key::Hs256(body.as_bytes().to_vec())),
            "hs256" => Err(KeyError::ShortSecret),
            "ed25519" => VerifyingKey::from_bytes(&bytes32("an ed25519 public key")?)
                .map(Key::Ed25519)
                .map_err(|_| KeyError::BadPublicKey),
            "ed25519-secret" => Ok(Key::Ed25519Secret(SigningKey::from_bytes(&bytes32(
                "an ed25519 secret key",
            )?))),
            other => Err(KeyError::UnknownKind(other.to_string())),
        }
    }

    /// The JWT `alg` this key signs and checks.
    pub fn alg(&self) -> &'static str {
        match self {
            Key::Hs256(_) => "HS256",
            Key::Ed25519(_) | Key::Ed25519Secret(_) => "EdDSA",
        }
    }

    /// The key that checks what this one signs, as text: the public half of
    /// an Ed25519 secret key; an HS256 secret checks its own tokens. (This,
    /// `sign`, `claims` and `issue` are the issuer's side; the Cloudflare
    /// relay only checks tokens and never calls them.)
    #[allow(dead_code)]
    pub fn public_text(&self) -> String {
        match self {
            Key::Hs256(s) => format!("hs256:{}", String::from_utf8_lossy(s)),
            Key::Ed25519(k) => format!("ed25519:{}", B64.encode(k.as_bytes())),
            Key::Ed25519Secret(k) => {
                format!("ed25519:{}", B64.encode(k.verifying_key().as_bytes()))
            }
        }
    }

    #[allow(dead_code)]
    fn sign(&self, data: &[u8]) -> Result<Vec<u8>, KeyError> {
        match self {
            Key::Hs256(s) => {
                // HMAC takes a key of any length.
                let mut mac = Hmac::<Sha256>::new_from_slice(s).expect("HMAC takes any key length");
                mac.update(data);
                Ok(mac.finalize().into_bytes().to_vec())
            }
            Key::Ed25519Secret(k) => Ok(k.sign(data).to_bytes().to_vec()),
            Key::Ed25519(_) => Err(KeyError::CannotSign),
        }
    }

    fn checks(&self, alg: &str, data: &[u8], sig: &[u8]) -> bool {
        if alg != self.alg() {
            return false;
        }
        match self {
            Key::Hs256(s) => {
                let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(s) else {
                    return false;
                };
                mac.update(data);
                mac.verify_slice(sig).is_ok()
            }
            Key::Ed25519(k) => Self::ed_checks(k, data, sig),
            Key::Ed25519Secret(k) => Self::ed_checks(&k.verifying_key(), data, sig),
        }
    }

    fn ed_checks(k: &VerifyingKey, data: &[u8], sig: &[u8]) -> bool {
        let Ok(sig) = ed25519_dalek::Signature::from_slice(sig) else {
            return false;
        };
        // Strict: no small-order keys or non-canonical signatures.
        k.verify_strict(data, &sig).is_ok()
    }
}

/// Every key in a key list (commas or whitespace between them).
pub fn parse_keys(text: &str) -> Result<Vec<Key>, KeyError> {
    let keys: Vec<Key> = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(Key::parse)
        .collect::<Result<_, _>>()?;
    if keys.is_empty() {
        return Err(KeyError::NoKeys);
    }
    Ok(keys)
}

/// What a relay with accounts checks login tokens against: the keys it
/// trusts, and, when set, the issuer (`iss`) and audience (`aud`) tokens
/// must name. Several keys let a relay trust several issuers, or roll a key
/// over without logging everybody out.
#[derive(Debug, Clone)]
pub struct Verifier {
    pub keys: Vec<Key>,
    pub issuer: Option<String>,
    pub audience: Option<String>,
}

impl Verifier {
    pub fn new(
        keys: &str,
        issuer: Option<String>,
        audience: Option<String>,
    ) -> Result<Verifier, KeyError> {
        let nonempty = |s: Option<String>| s.filter(|s| !s.trim().is_empty());
        Ok(Verifier {
            keys: parse_keys(keys)?,
            issuer: nonempty(issuer),
            audience: nonempty(audience),
        })
    }

    /// Check a login token at `now` (seconds since 1970): its signature,
    /// expiry, issuer and audience. Returns the player's account, or why not.
    pub fn verify(&self, token: &str, now: u64) -> Result<Account, TokenError> {
        let claims = self.claims(token)?;
        let num = |k: &str| claims.get(k).and_then(Value::as_f64);
        let text = |k: &str| claims.get(k).and_then(Value::as_str);
        let exp = num("exp").ok_or(TokenError::NoExpiry)?;
        if exp + LEEWAY as f64 <= now as f64 {
            return Err(TokenError::Expired);
        }
        if num("nbf").is_some_and(|nbf| nbf > (now + LEEWAY) as f64) {
            return Err(TokenError::NotYetValid);
        }
        if let Some(iss) = &self.issuer
            && text("iss") != Some(iss.as_str())
        {
            return Err(TokenError::WrongIssuer(iss.clone()));
        }
        if let Some(aud) = &self.audience {
            let ok = match claims.get("aud") {
                Some(Value::String(a)) => a == aud,
                Some(Value::Array(a)) => a.iter().any(|a| a.as_str() == Some(aud.as_str())),
                _ => false,
            };
            if !ok {
                return Err(TokenError::WrongAudience(aud.clone()));
            }
        }
        let id = text("sub")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(TokenError::NoAccount)?;
        if id.chars().count() > MAX_ID || id.chars().any(char::is_control) {
            return Err(TokenError::BadAccount);
        }
        let name = text("name")
            .or(text("preferred_username"))
            .map(clean_name)
            .filter(|n| !n.is_empty());
        Ok(Account {
            id: id.into(),
            name: name.unwrap_or_else(|| clean_name(id)),
        })
    }

    /// The claims of a token signed by one of our keys (not yet checked
    /// for expiry and the rest).
    fn claims(&self, token: &str) -> Result<Value, TokenError> {
        let mut parts = token.trim().split('.');
        let (Some(h), Some(c), Some(s), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(TokenError::NotJwt);
        };
        let json_of = |part: &str| -> Result<Value, TokenError> {
            crate::load::load::<crate::load::Json>(
                &B64.decode(part).map_err(|_| TokenError::NotJwt)?,
            )
            .map(|j| j.0)
            .map_err(|_| TokenError::NotJwt)
        };
        let header = json_of(h)?;
        let alg = header.get("alg").and_then(Value::as_str).unwrap_or("");
        let sig = B64.decode(s).map_err(|_| TokenError::NotJwt)?;
        let signed = &token.trim().as_bytes()[..h.len() + 1 + c.len()];
        if !self.keys.iter().any(|k| k.checks(alg, signed, &sig)) {
            return Err(TokenError::UntrustedSignature {
                alg: alg.to_string(),
            });
        }
        let claims = json_of(c)?;
        if !claims.is_object() {
            return Err(TokenError::NotJwt);
        }
        Ok(claims)
    }
}

/// A display name as other players see it: no control characters (nor the
/// invisible and text-direction ones that make a name pose as another),
/// trimmed, at most `MAX_NAME` characters.
pub fn clean_name(name: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
    };
    let s: String = name.chars().filter(|&c| !hidden(c)).collect();
    s.trim()
        .chars()
        .take(MAX_NAME)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The claims of a login token for `account`, good from `now` for `ttl`
/// seconds. An issuer (a login service, or `gay-engine token`) signs these
/// with `issue`.
#[allow(dead_code)]
pub fn claims(
    account: &Account,
    now: u64,
    ttl: u64,
    issuer: Option<&str>,
    audience: Option<&str>,
) -> Value {
    let mut c = json!({"sub": account.id, "name": account.name, "iat": now, "exp": now + ttl});
    if let Some(i) = issuer {
        c["iss"] = json!(i);
    }
    if let Some(a) = audience {
        c["aud"] = json!(a);
    }
    c
}

/// Sign `claims` into a login token (a JWT).
#[allow(dead_code)]
pub fn issue(key: &Key, claims: &Value) -> Result<String, KeyError> {
    let header = json!({"alg": key.alg(), "typ": "JWT"});
    let body = format!(
        "{}.{}",
        B64.encode(header.to_string()),
        B64.encode(claims.to_string())
    );
    let sig = key.sign(body.as_bytes())?;
    Ok(format!("{body}.{}", B64.encode(sig)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;
    const SECRET: &str = "hs256:0123456789abcdef0123456789abcdef";

    fn ann() -> Account {
        Account {
            id: "test:ann".into(),
            name: "Ann".into(),
        }
    }

    fn ed_secret(byte: u8) -> Key {
        Key::parse(&format!("ed25519-secret:{}", B64.encode([byte; 32]))).unwrap()
    }

    #[test]
    fn keys_parse_and_never_print() {
        assert!(matches!(Key::parse(SECRET), Ok(Key::Hs256(_))));
        assert!(Key::parse("hs256:short").unwrap_err() == KeyError::ShortSecret);
        assert!(
            Key::parse("rsa:abc")
                .unwrap_err()
                .to_string()
                .contains("unknown")
        );
        assert!(Key::parse("nothing").is_err());
        let secret = ed_secret(7);
        let public = Key::parse(&secret.public_text()).unwrap();
        assert!(matches!(public, Key::Ed25519(_)));
        assert_eq!(public.public_text(), secret.public_text());
        assert!(
            Key::parse("ed25519:AAAA")
                .unwrap_err()
                .to_string()
                .contains("32 bytes")
        );
        assert_eq!(format!("{secret:?}"), "Key::Ed25519Secret(..)");
        assert_eq!(
            parse_keys(&format!("{SECRET}, {}\n", secret.public_text()))
                .unwrap()
                .len(),
            2
        );
        assert!(parse_keys(" , ").is_err());
    }

    #[test]
    fn valid_tokens_name_the_account() {
        for key in [Key::parse(SECRET).unwrap(), ed_secret(1)] {
            let v = Verifier::new(&key.public_text(), None, None).unwrap();
            let t = issue(&key, &claims(&ann(), NOW, 3600, None, None)).unwrap();
            assert_eq!(v.verify(&t, NOW + 10), Ok(ann()));
        }
        // No name: the id stands in; names are cleaned and cut.
        let key = Key::parse(SECRET).unwrap();
        let v = Verifier::new(SECRET, None, None).unwrap();
        let t = issue(&key, &json!({"sub": "github:42", "exp": NOW + 60})).unwrap();
        assert_eq!(v.verify(&t, NOW).unwrap().name, "github:42");
        let long = format!(" A\u{7}{} ", "b".repeat(40));
        let t = issue(&key, &json!({"sub": "x", "name": long, "exp": NOW + 60})).unwrap();
        assert_eq!(
            v.verify(&t, NOW).unwrap().name,
            format!("A{}", "b".repeat(31))
        );
        assert_eq!(clean_name("\u{202E}nnA\u{200B}"), "nnA");
    }

    #[test]
    fn expired_tokens_are_refused() {
        let key = ed_secret(2);
        let v = Verifier::new(&key.public_text(), None, None).unwrap();
        let t = issue(&key, &claims(&ann(), NOW, 600, None, None)).unwrap();
        assert!(
            v.verify(&t, NOW + 600 + LEEWAY - 1).is_ok(),
            "a little clock skew is fine"
        );
        assert!(v.verify(&t, NOW + 600 + LEEWAY).unwrap_err() == TokenError::Expired);
        let forever = issue(&key, &json!({"sub": "a"})).unwrap();
        assert!(v.verify(&forever, NOW).unwrap_err() == TokenError::NoExpiry);
        let later = issue(
            &key,
            &json!({"sub": "a", "exp": NOW + 9999, "nbf": NOW + 3600}),
        )
        .unwrap();
        assert!(v.verify(&later, NOW).unwrap_err() == TokenError::NotYetValid);
    }

    #[test]
    fn bad_signatures_are_refused() {
        let ours = ed_secret(3);
        let v = Verifier::new(&ours.public_text(), None, None).unwrap();
        let c = claims(&ann(), NOW, 600, None, None);
        // Someone else's key.
        let theirs = issue(&ed_secret(4), &c).unwrap();
        assert!(
            v.verify(&theirs, NOW)
                .unwrap_err()
                .to_string()
                .contains("signature")
        );
        // Our signature on other claims.
        let good = issue(&ours, &c).unwrap();
        let forged = issue(
            &ours,
            &claims(
                &Account {
                    id: "test:root".into(),
                    name: "root".into(),
                },
                NOW,
                600,
                None,
                None,
            ),
        )
        .unwrap();
        let parts: Vec<&str> = good.split('.').collect();
        let swapped = format!(
            "{}.{}.{}",
            parts[0],
            forged.split('.').nth(1).unwrap(),
            parts[2]
        );
        assert!(
            v.verify(&swapped, NOW)
                .unwrap_err()
                .to_string()
                .contains("signature")
        );
        // alg none, and an HS256 token "signed" with the public key's text.
        let none = format!("{}.{}.", B64.encode(r#"{"alg":"none"}"#), parts[1]);
        assert!(v.verify(&none, NOW).is_err());
        let confused = issue(&Key::Hs256(ours.public_text().into_bytes()), &c).unwrap();
        assert!(v.verify(&confused, NOW).is_err());
        // Junk.
        for junk in ["", "a.b", "a.b.c", "a.b.c.d", &good.replace('.', "")] {
            assert!(v.verify(junk, NOW).is_err(), "{junk:?}");
        }
    }

    #[test]
    fn issuer_and_audience_are_checked_when_set() {
        let key = Key::parse(SECRET).unwrap();
        let v = Verifier::new(
            SECRET,
            Some("gay-login".into()),
            Some("relay.example".into()),
        )
        .unwrap();
        let ok = issue(
            &key,
            &claims(&ann(), NOW, 60, Some("gay-login"), Some("relay.example")),
        )
        .unwrap();
        assert!(v.verify(&ok, NOW).is_ok());
        let list = issue(&key, &json!({"sub": "a", "exp": NOW + 60, "iss": "gay-login", "aud": ["x", "relay.example"]})).unwrap();
        assert!(v.verify(&list, NOW).is_ok());
        let wrong_aud = issue(
            &key,
            &claims(&ann(), NOW, 60, Some("gay-login"), Some("other.example")),
        )
        .unwrap();
        assert!(
            v.verify(&wrong_aud, NOW)
                .unwrap_err()
                .to_string()
                .contains("aud")
        );
        let no_aud = issue(&key, &claims(&ann(), NOW, 60, Some("gay-login"), None)).unwrap();
        assert!(
            v.verify(&no_aud, NOW)
                .unwrap_err()
                .to_string()
                .contains("aud")
        );
        let wrong_iss = issue(
            &key,
            &claims(&ann(), NOW, 60, Some("evil"), Some("relay.example")),
        )
        .unwrap();
        assert!(
            v.verify(&wrong_iss, NOW)
                .unwrap_err()
                .to_string()
                .contains("iss")
        );
        // A relay that sets neither takes any issuer and audience.
        let open = Verifier::new(SECRET, Some(" ".into()), None).unwrap();
        assert!(open.verify(&wrong_iss, NOW).is_ok());
    }
}
