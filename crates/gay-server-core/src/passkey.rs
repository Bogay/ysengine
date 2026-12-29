//! Passkeys (WebAuthn): what a browser answers for one, checked.
//!
//! - `{"passkey-made" {"made" {"client" "auth" "key"} "challenge" hex "url" u}}`:
//!   a new passkey, `{"ok" true "id" i "key" k "alg" a "can-sync" b "synced" b}`
//!   with the id and the key to keep.
//! - `{"passkey-check" {"given" {"client" "auth" "signature"} "key" k "challenge" hex "url" u}}`:
//!   someone who signs in with one, `{"ok" true "can-sync" b "synced" b}`.
//!
//! Both answer `{"ok" false "error" why}` otherwise. The parts are the
//! browser's `clientDataJSON`, `authenticatorData`, `getPublicKey()` and
//! `signature` in unpadded base64url; `challenge` is what `random-hex` gave
//! the page, `url` the site's own address (never the request's Host, which a
//! client makes up).
//!
//! Checked: the browser was asked for this (`type`), with this challenge, by
//! a page of this very origin that is in no other site's frame; the passkey is
//! for this host name; its owner was there and showed who they are; and to sign in,
//! the signature over all that (ES256, RS256 or EdDSA) by the kept key.
//!
//! Not checked: which make of authenticator it is (attestation, not asked
//! for), so `passkey-made` believes the page: only let someone add one who
//! is signed in. Nor the signature counter, which synced passkeys leave at 0.

use crate::crypto::same;
use crate::load::{b64url_decode, load, JwkKey, PasskeyAuth, PasskeyClient, PasskeyKey};
use crate::oidc::signature_check;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// The fewest bytes of a challenge.
const MIN_CHALLENGE: usize = 16;

fn text<'a>(body: &'a Value, k: &str) -> &'a str {
    body.get(k).and_then(Value::as_str).unwrap_or("")
}

/// One part of what the page sent, decoded.
fn part(from: &Value, k: &str) -> Result<Vec<u8>, String> {
    let t = text(from, k);
    if t.is_empty() {
        return Err(format!("the passkey answer has no {k}"));
    }
    b64url_decode(t).ok_or_else(|| format!("the passkey answer's {k} is not base64url"))
}

/// The origin and host name of the site's address. A browser has passkeys
/// for a host with a name only, on https or on localhost.
fn site(url: &str) -> Result<(String, String), String> {
    let u = url::Url::parse(url).map_err(|_| "passkeys want \"url\", the site's own address".to_string())?;
    let host = u.domain().unwrap_or("").to_string();
    let local = host == "localhost" || host.ends_with(".localhost");
    match u.scheme() {
        _ if host.is_empty() => Err("passkeys want a \"url\" with a host name".into()),
        "https" => Ok((u.origin().ascii_serialization(), host)),
        "http" if local => Ok((u.origin().ascii_serialization(), host)),
        _ => Err("passkeys want an https \"url\"".into()),
    }
}

/// The challenge as the browser writes it, from the hex the app kept.
fn challenge(hex: &str) -> Result<String, String> {
    let wrong = || format!("passkeys want a \"challenge\" of {MIN_CHALLENGE} bytes or more, as random-hex gives");
    if !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) || hex.len() < MIN_CHALLENGE * 2 {
        return Err(wrong());
    }
    let bytes: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()).collect();
    Ok(B64.encode(bytes.ok_or_else(wrong)?))
}

/// What both asks check. Gives the authenticator data, and the bytes a signature covers.
fn checked(kind: &str, from: &Value, body: &Value) -> Result<(PasskeyAuth, Vec<u8>), String> {
    let (origin, host) = site(text(body, "url"))?;
    let expected = challenge(text(body, "challenge"))?;
    let (client, mut signed) = (part(from, "client")?, part(from, "auth")?);
    let said = load::<PasskeyClient>(&client).map_err(|e| e.0)?;
    let auth = load::<PasskeyAuth>(&signed).map_err(|e| e.0)?;
    if said.kind != kind {
        return Err("the passkey answer is for something else".into());
    }
    if !same(said.challenge.as_bytes(), expected.as_bytes()) {
        return Err("the passkey answer is for another challenge".into());
    }
    if said.origin != origin || said.framed {
        return Err("the passkey was asked for by another site".into());
    }
    if auth.host_hash != <[u8; 32]>::from(Sha256::digest(&host)) {
        return Err("the passkey is for another host".into());
    }
    if !auth.present || !auth.verified {
        return Err("the passkey's owner didn't show who they are".into());
    }
    signed.extend_from_slice(&Sha256::digest(&client));
    Ok((auth, signed))
}

fn made(body: &Value) -> Result<Value, String> {
    let from = body.get("made").unwrap_or(&Value::Null);
    let (auth, _) = checked("webauthn.create", from, body)?;
    let id = auth.id.ok_or("the passkey answer has no new passkey")?;
    let key = part(from, "key")?;
    let PasskeyKey(k) = load::<PasskeyKey>(&key).map_err(|e| e.0)?;
    let alg = match k {
        JwkKey::P256 { .. } => "ES256",
        JwkKey::Rsa { .. } => "RS256",
        JwkKey::Ed25519 { .. } => "EdDSA",
    };
    Ok(json!({"ok": true, "id": B64.encode(id), "key": B64.encode(key), "alg": alg, "can-sync": auth.can_sync, "synced": auth.synced}))
}

fn check(body: &Value) -> Result<Value, String> {
    let from = body.get("given").unwrap_or(&Value::Null);
    let (auth, signed) = checked("webauthn.get", from, body)?;
    let sig = part(from, "signature")?;
    let key = b64url_decode(text(body, "key")).ok_or("passkey-check wants the \"key\" that passkey-made gave")?;
    let PasskeyKey(key) = load::<PasskeyKey>(&key).map_err(|_| "passkey-check wants the \"key\" that passkey-made gave".to_string())?;
    let ok = match &key {
        JwkKey::P256 { x, y } => signature_check::es256_der(x, y, &signed, &sig),
        JwkKey::Rsa { n, e } => signature_check::rs256(n, e, &signed, &sig),
        JwkKey::Ed25519 { x } => signature_check::eddsa(x, &signed, &sig),
    };
    if !ok {
        return Err("the signature is not this passkey's".into());
    }
    Ok(json!({"ok": true, "can-sync": auth.can_sync, "synced": auth.synced}))
}

/// Do `passkey-made` or `passkey-check`; None for another kind of ask.
pub fn perform(kind: &str, body: &Value) -> Option<Value> {
    let r = match kind {
        "passkey-made" => made(body),
        "passkey-check" => check(body),
        _ => return None,
    };
    Some(r.unwrap_or_else(|e| json!({"ok": false, "error": e})))
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://localhost:9911";

    /// What Chromium's virtual authenticator answered at [`URL`], for each kind of key.
    fn answers() -> Vec<(String, Value)> {
        let v = load::<crate::load::Json>(include_bytes!("../testdata/passkeys.json")).unwrap().0;
        v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    fn ask_made(a: &Value) -> Value {
        json!({"made": a["made"], "challenge": a["made-challenge"], "url": URL})
    }

    fn ask_check(a: &Value) -> Value {
        json!({"given": a["given"], "key": a["made"]["key"], "challenge": a["challenge"], "url": URL})
    }

    fn error(kind: &str, body: &Value) -> String {
        let r = perform(kind, body).unwrap();
        assert_eq!(r["ok"], false, "{r}");
        r["error"].as_str().unwrap().to_string()
    }

    /// The same body with one thing changed.
    fn with(body: &Value, at: &str, v: Value) -> Value {
        let mut b = body.clone();
        *b.pointer_mut(at).unwrap() = v;
        b
    }

    /// One part with its bytes changed.
    fn bent(body: &Value, at: &str, f: impl FnOnce(&mut Vec<u8>)) -> Value {
        let mut bytes = B64.decode(body.pointer(at).unwrap().as_str().unwrap()).unwrap();
        f(&mut bytes);
        with(body, at, json!(B64.encode(bytes)))
    }

    #[test]
    fn a_passkey_is_made_and_signs_in() {
        for (alg, a) in answers() {
            let made = perform("passkey-made", &ask_made(&a)).unwrap();
            assert_eq!(made, json!({"ok": true, "id": a["id"], "key": a["made"]["key"], "alg": alg, "can-sync": false, "synced": false}));
            assert_eq!(perform("passkey-check", &ask_check(&a)).unwrap(), json!({"ok": true, "can-sync": false, "synced": false}), "{alg}");
            // A path or a slash at the end of PUBLIC_URL changes nothing.
            assert_eq!(perform("passkey-check", &with(&ask_check(&a), "/url", json!("http://localhost:9911/x/"))).unwrap()["ok"], true);
        }
        assert!(perform("passkey", &json!({})).is_none());
    }

    #[test]
    fn what_was_signed_cannot_change() {
        for (alg, a) in answers() {
            let ask = ask_check(&a);
            for bad in [
                bent(&ask, "/given/auth", |b| b[36] ^= 1),
                bent(&ask, "/given/signature", |b| *b.last_mut().unwrap() ^= 1),
                bent(&ask, "/given/signature", |b| b.truncate(8)),
                bent(&ask, "/given/client", |b| b.push(b' ')),
            ] {
                assert!(error("passkey-check", &bad).contains("not this passkey's"), "{alg}");
            }
            for (other, o) in answers().iter().filter(|(k, _)| *k != alg) {
                assert!(error("passkey-check", &with(&ask, "/key", o["made"]["key"].clone())).contains("not this passkey's"), "{alg} with the {other} key");
            }
        }
    }

    #[test]
    fn it_is_for_this_site_this_challenge_and_this_use() {
        let (_, a) = answers().remove(0);
        for (kind, ask) in [("passkey-made", ask_made(&a)), ("passkey-check", ask_check(&a))] {
            let url = |u: &str| error(kind, &with(&ask, "/url", json!(u)));
            assert!(url("http://localhost:9912").contains("another site"));
            assert!(url("https://localhost:9911").contains("another site"));
            assert!(url("https://games.example").contains("another site"));
            assert!(url("http://games.example").contains("https"), "http only on localhost");
            assert!(url("https://10.0.0.1").contains("host name"));
            assert!(url("").contains("address"));
            let challenge = |c: &str| error(kind, &with(&ask, "/challenge", json!(c)));
            assert!(challenge(&"ab".repeat(32)).contains("another challenge"));
            for none in ["", "ab", "not hex at all, but long enough to be one", &"ab".repeat(15)] {
                assert!(challenge(none).contains("16 bytes"), "{none:?}");
            }
        }
        // The answer to making one is no answer to signing in, nor the other way round.
        let making = json!({"client": a["made"]["client"], "auth": a["made"]["auth"], "signature": a["given"]["signature"]});
        let ask = with(&with(&ask_check(&a), "/given", making), "/challenge", a["made-challenge"].clone());
        assert!(error("passkey-check", &ask).contains("something else"));
        let using = json!({"client": a["given"]["client"], "auth": a["given"]["auth"], "key": a["made"]["key"]});
        let ask = with(&with(&ask_made(&a), "/made", using), "/challenge", a["challenge"].clone());
        assert!(error("passkey-made", &ask).contains("something else"));
    }

    #[test]
    fn the_browser_s_words_are_read_whole() {
        let (_, a) = answers().remove(0);
        let ask = ask_made(&a);
        let flags = |f: u8| perform("passkey-made", &bent(&ask, "/made/auth", |b| b[32] = f)).unwrap();
        // Present 1, verified 4, can sync 8, synced 16, a new passkey 64.
        assert!(flags(64 | 4)["error"].as_str().unwrap().contains("who they are"));
        assert!(flags(64 | 1)["error"].as_str().unwrap().contains("who they are"));
        assert_eq!(flags(64 | 5 | 8)["can-sync"], true);
        assert_eq!(flags(64 | 5 | 8 | 16)["synced"], true);
        assert_eq!(flags(64 | 5 | 16)["ok"], false, "synced, but can't be");
        assert!(flags(5)["error"].as_str().unwrap().contains("more than it says"));
        assert!(error("passkey-made", &bent(&ask, "/made/auth", |b| b[0] ^= 1)).contains("another host"));
        let framed = |more: &str| {
            bent(&ask, "/made/client", |b| {
                b.pop();
                b.extend_from_slice(more.as_bytes());
            })
        };
        assert_eq!(perform("passkey-made", &framed(r#","crossOrigin":false}"#)).unwrap()["ok"], true);
        assert!(error("passkey-made", &framed(r#","crossOrigin":true}"#)).contains("another site"));
        assert!(error("passkey-made", &framed(r#","topOrigin":"https://evil.example"}"#)).contains("another site"));
        for cut in [0, 31, 36, 40, 54, 60] {
            assert_eq!(perform("passkey-made", &bent(&ask, "/made/auth", |b| b.truncate(cut))).unwrap()["ok"], false, "{cut} bytes");
        }
    }

    #[test]
    fn a_key_it_cannot_use_is_refused_when_it_is_made() {
        for (alg, a) in answers() {
            let ask = ask_made(&a);
            assert!(error("passkey-made", &bent(&ask, "/made/key", |b| b.push(0))).contains("its key"), "{alg}");
            assert!(error("passkey-made", &bent(&ask, "/made/key", |b| b.truncate(20))).contains("its key"), "{alg}");
        }
        let (_, a) = answers().remove(0);
        assert!(error("passkey-made", &with(&ask_made(&a), "/made/key", json!(""))).contains("no key"));
        assert!(error("passkey-made", &with(&ask_made(&a), "/made", json!(null))).contains("no client"));
        assert!(error("passkey-check", &with(&ask_check(&a), "/key", json!("AAAA"))).contains("passkey-made gave"));
    }
}
