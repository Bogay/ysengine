//! What a browser hands over from a passkey (WebAuthn): `clientDataJSON`,
//! the authenticator data and a public key as SubjectPublicKeyInfo. Whether
//! any of it is true is for gay-server's `passkey-check` to say.

use super::{bad, Fuzzable, InputKind, JwkKey, LoadError, RSA_MAX_BYTES, RSA_MIN_BYTES};
use serde_json::Value;

/// The most bytes of each part that are read. Real ones take a few hundred.
pub const MAX_PASSKEY_PART: usize = 8 * 1024;

/// The longest credential id (the spec's limit).
pub const MAX_PASSKEY_ID: usize = 1023;

fn wrong(what: &str) -> LoadError {
    LoadError(format!("that is no passkey answer: {what}"))
}

/// `clientDataJSON`: what the browser says it was asked, and by which page.
#[derive(Debug, Clone, PartialEq)]
pub struct PasskeyClient {
    /// `webauthn.create` or `webauthn.get`.
    pub kind: String,
    /// The challenge, in unpadded base64url.
    pub challenge: String,
    pub origin: String,
    /// The page was in a frame of another site.
    pub framed: bool,
}

impl Fuzzable for PasskeyClient {
    const KINDS: &'static [InputKind] = &[InputKind::Passkey];
    type Input<'a> = &'a [u8];
    fn parse(data: &[u8]) -> Result<PasskeyClient, LoadError> {
        if data.len() > MAX_PASSKEY_PART {
            return Err(wrong("its client data is too long"));
        }
        let v: Value = serde_json::from_slice(data).map_err(bad)?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string).ok_or_else(|| wrong(&format!("its client data has no {k}")));
        let not_framed = matches!(v.get("crossOrigin"), None | Some(Value::Bool(false))) && matches!(v.get("topOrigin"), None | Some(Value::Null));
        Ok(PasskeyClient { kind: s("type")?, challenge: s("challenge")?, origin: s("origin")?, framed: !not_framed })
    }
}

/// The authenticator data: a hash of the site's host name, flags, and for a new passkey its id.
#[derive(Debug, Clone, PartialEq)]
pub struct PasskeyAuth {
    /// The SHA-256 of the host name (the RP ID).
    pub host_hash: [u8; 32],
    /// Someone was there (the UP flag).
    pub present: bool,
    /// They showed who they are, by a fingerprint, a face or a PIN (UV).
    pub verified: bool,
    /// The passkey may be copied to the owner's other devices (BE).
    pub can_sync: bool,
    /// It is copied now (BS).
    pub synced: bool,
    /// A new passkey's id.
    pub id: Option<Vec<u8>>,
}

impl Fuzzable for PasskeyAuth {
    const KINDS: &'static [InputKind] = &[InputKind::Passkey];
    type Input<'a> = &'a [u8];
    fn parse(data: &[u8]) -> Result<PasskeyAuth, LoadError> {
        let short = || wrong("its authenticator data is cut short");
        if data.len() > MAX_PASSKEY_PART {
            return Err(wrong("its authenticator data is too long"));
        }
        let (hash, rest) = data.split_first_chunk::<32>().ok_or_else(short)?;
        let (flags, rest) = rest.split_first().ok_or_else(short)?;
        // The signature counter: synced passkeys leave it at 0, so nothing reads it.
        let (_, rest) = rest.split_first_chunk::<4>().ok_or_else(short)?;
        let flag = |bit: u8| flags & (1 << bit) != 0;
        let (can_sync, synced) = (flag(3), flag(4));
        if synced && !can_sync {
            return Err(wrong("it is copied, and can't be"));
        }
        let id = if flag(6) {
            // The kind of authenticator (AAGUID), then the id with its length; its key in CBOR
            // follows, which the browser also gives as SubjectPublicKeyInfo.
            let (_, rest) = rest.split_first_chunk::<16>().ok_or_else(short)?;
            let (len, rest) = rest.split_first_chunk::<2>().ok_or_else(short)?;
            let len = usize::from(u16::from_be_bytes(*len));
            if len == 0 || len > MAX_PASSKEY_ID {
                return Err(wrong("its id has no good length"));
            }
            let (id, _) = rest.split_at_checked(len).ok_or_else(short)?;
            Some(id.to_vec())
        } else if !flag(7) && !rest.is_empty() {
            return Err(wrong("its authenticator data has more than it says"));
        } else {
            None
        };
        Ok(PasskeyAuth { host_hash: *hash, present: flag(0), verified: flag(2), can_sync, synced, id })
    }
}

/// A public key as DER SubjectPublicKeyInfo, what `getPublicKey()` gives:
/// P-256 (uncompressed), Ed25519, or RSA of 2048 to 4096 bits.
#[derive(Debug, Clone, PartialEq)]
pub struct PasskeyKey(pub JwkKey);

/// What stands before the point of a P-256 key, before an Ed25519 key, and the
/// name of RSA: DER has one way to write each.
const P256: &[u8] = &[0x30, 0x59, 0x30, 0x13, 6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7, 3, 0x42, 0, 4];
const ED25519: &[u8] = &[0x30, 0x2a, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 3, 0x21, 0];
const RSA: &[u8] = &[0x30, 0x0d, 6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1, 5, 0];

/// One DER value with this tag: its bytes, and what comes after it.
fn der(b: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (len, rest) = b.strip_prefix(&[tag])?.split_first()?;
    let (len, rest) = match len {
        0..=0x7f => (usize::from(*len), rest),
        0x81 => {
            let (n, rest) = rest.split_first()?;
            (usize::from(*n), rest)
        }
        0x82 => {
            let (n, rest) = rest.split_first_chunk::<2>()?;
            (usize::from(u16::from_be_bytes(*n)), rest)
        }
        _ => return None,
    };
    rest.split_at_checked(len)
}

/// The same, with nothing after it.
fn only(b: &[u8], tag: u8) -> Option<&[u8]> {
    der(b, tag).filter(|(_, rest)| rest.is_empty()).map(|(v, _)| v)
}

/// A positive DER integer's bytes, without the zero that keeps it positive.
fn positive(b: &[u8]) -> Option<&[u8]> {
    let n = match b {
        [0, rest @ ..] if rest.first().is_some_and(|x| *x >= 0x80) => rest,
        [1..=0x7f, ..] => b,
        _ => return None,
    };
    Some(n)
}

fn rsa(b: &[u8]) -> Option<JwkKey> {
    let bits = only(only(b, 0x30)?.strip_prefix(RSA)?, 3)?;
    let numbers = only(bits.strip_prefix(&[0])?, 0x30)?;
    let (n, rest) = der(numbers, 2)?;
    let (n, e) = (positive(n)?, positive(only(rest, 2)?)?);
    ((RSA_MIN_BYTES..=RSA_MAX_BYTES).contains(&n.len()) && e.len() <= 8).then(|| JwkKey::Rsa { n: n.to_vec(), e: e.to_vec() })
}

impl Fuzzable for PasskeyKey {
    const KINDS: &'static [InputKind] = &[InputKind::Passkey];
    type Input<'a> = &'a [u8];
    fn parse(data: &[u8]) -> Result<PasskeyKey, LoadError> {
        let key = if let Some(point) = data.strip_prefix(P256) {
            point.split_first_chunk::<32>().and_then(|(x, y)| Some(JwkKey::P256 { x: *x, y: y.try_into().ok()? }))
        } else if let Some(x) = data.strip_prefix(ED25519) {
            x.try_into().ok().map(|x| JwkKey::Ed25519 { x })
        } else {
            rsa(data)
        };
        key.map(PasskeyKey).ok_or_else(|| wrong("its key is not a P-256, Ed25519 or RSA key"))
    }
}
