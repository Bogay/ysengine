//! Password hashes, JWK Sets and PEM files: the loader's readers of hashes and keys.

use super::{bad, Fuzzable, InputKind, LoadError};
use serde_json::Value;

/// A password hash as gay-server stores it, a PHC string:
/// `$argon2id$v=19$m=19456,t=2,p=1$<salt>$<hash>` or
/// `$pbkdf2-sha256$i=100000$<salt>$<hash>`, salt and hash in unpadded
/// standard base64. Read from the app's own database, which a leak or a
/// bug can fill with anything.
#[derive(Debug, Clone, PartialEq)]
pub struct PasswordHash {
    pub alg: PasswordAlg,
    pub salt: Vec<u8>,
    pub hash: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PasswordAlg {
    /// Memory in KiB, iterations, lanes.
    Argon2id { m: u32, t: u32, p: u32 },
    /// Iterations.
    Pbkdf2Sha256 { i: u32 },
}

/// The most argon2id memory (KiB) and iterations, and PBKDF2 iterations, a
/// stored hash may ask for: past these it is refused, not run. 256 MiB
/// keeps `limits.hashes` checks at once from taking the machine's memory.
pub const MAX_ARGON2_M: u32 = 1 << 18;
pub const MAX_ARGON2_T: u32 = 16;
pub const MAX_PBKDF2_I: u32 = 10_000_000;

impl PasswordHash {
    /// As a PHC string.
    pub fn to_phc(&self) -> String {
        let (salt, hash) = (phc_b64(&self.salt), phc_b64(&self.hash));
        match self.alg {
            PasswordAlg::Argon2id { m, t, p } => format!("$argon2id$v=19$m={m},t={t},p={p}${salt}${hash}"),
            PasswordAlg::Pbkdf2Sha256 { i } => format!("$pbkdf2-sha256$i={i}${salt}${hash}"),
        }
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Unpadded standard base64, as PHC strings have it.
pub fn phc_b64(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let byte = |i: usize| c.get(i).map_or(0, |b| u32::from(*b));
        let n = byte(0) << 16 | byte(1) << 8 | byte(2);
        out.extend((0..=c.len()).filter_map(|i| B64.get((n >> (18 - 6 * i) & 63) as usize)).map(|b| char::from(*b)));
    }
    out
}

fn phc_unb64(t: &str) -> Option<Vec<u8>> {
    if t.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(t.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in t.bytes() {
        acc = acc << 6 | B64.iter().position(|x| *x == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // Leftover bits must be zero, so each text has one reading.
    (acc == 0).then_some(out)
}

impl Fuzzable for PasswordHash {
    const KINDS: &'static [InputKind] = &[InputKind::PasswordHash];
    type Input<'a> = &'a str;
    fn parse(text: &str) -> Result<PasswordHash, LoadError> {
        let bad = |why: &str| LoadError(format!("not a password hash gay-server makes: {why}"));
        let parts: Vec<&str> = text.split('$').collect();
        let num = |v: Option<&str>, what: &str, lo: u32, hi: u32| -> Result<u32, LoadError> {
            let v = v.ok_or_else(|| bad(&format!("no {what}")))?;
            if v.is_empty() || v.len() > 10 || !v.bytes().all(|b| b.is_ascii_digit()) || (v.len() > 1 && v.starts_with('0')) {
                return Err(bad(&format!("{what} is not a number")));
            }
            let n: u64 = v.bytes().fold(0, |a, b| a * 10 + (b - b'0') as u64);
            if n < lo as u64 || n > hi as u64 {
                return Err(bad(&format!("{what} {n} is outside {lo} to {hi}")));
            }
            Ok(n as u32)
        };
        let (alg, salt, hash) = match parts.as_slice() {
            ["", "argon2id", "v=19", params, salt, hash] => {
                let mut kv = params.split(',').map(|p| p.split_once('='));
                let (Some(Some(("m", m))), Some(Some(("t", t))), Some(Some(("p", p))), None) = (kv.next(), kv.next(), kv.next(), kv.next()) else {
                    return Err(bad("argon2id wants m=..,t=..,p=.."));
                };
                let p = num(Some(p), "p", 1, 16)?;
                let m = num(Some(m), "m", 8 * p, MAX_ARGON2_M)?;
                let t = num(Some(t), "t", 1, MAX_ARGON2_T)?;
                (PasswordAlg::Argon2id { m, t, p }, salt, hash)
            }
            ["", "pbkdf2-sha256", i, salt, hash] => {
                let i = num(i.strip_prefix("i="), "i", 1, MAX_PBKDF2_I)?;
                (PasswordAlg::Pbkdf2Sha256 { i }, salt, hash)
            }
            _ => return Err(bad("an unknown format")),
        };
        let salt = phc_unb64(salt).filter(|s| (8..=64).contains(&s.len())).ok_or_else(|| bad("a bad salt"))?;
        let hash = phc_unb64(hash).filter(|h| (16..=64).contains(&h.len())).ok_or_else(|| bad("a bad hash"))?;
        Ok(PasswordHash { alg, salt, hash })
    }
}

/// Most keys read from one JWK Set, and the RSA modulus sizes taken (2048
/// to 4096 bits: smaller is weak, larger only makes checks slow).
pub const MAX_JWKS: usize = 64;
pub const RSA_MIN_BYTES: usize = 256;
pub const RSA_MAX_BYTES: usize = 512;

/// A provider's signing keys (a JWK Set, RFC 7517): the ones gay-server can
/// check ID tokens with. A key for another use (`"use"` other than `sig`),
/// of another type or curve, or malformed, is left out, not an error: a
/// provider's set may hold keys for others.
#[derive(Debug, Clone, PartialEq)]
pub struct Jwks(pub Vec<Jwk>);

#[derive(Debug, Clone, PartialEq)]
pub struct Jwk {
    pub kid: Option<String>,
    /// The `alg` the key says it is for, if it says.
    pub alg: Option<String>,
    pub key: JwkKey,
}

#[derive(Debug, Clone, PartialEq)]
pub enum JwkKey {
    /// RS256: the modulus and exponent, big-endian, no leading zeros.
    Rsa { n: Vec<u8>, e: Vec<u8> },
    /// ES256: the P-256 point.
    P256 { x: [u8; 32], y: [u8; 32] },
    /// EdDSA with Ed25519.
    Ed25519 { x: [u8; 32] },
}

/// Unpadded base64url (JOSE's encoding), strict: one reading per text.
pub fn b64url_decode(t: &str) -> Option<Vec<u8>> {
    if t.bytes().any(|b| b == b'+' || b == b'/' || b == b'=') {
        return None;
    }
    phc_unb64(&t.replace('-', "+").replace('_', "/"))
}

impl Jwk {
    fn read(v: &Value) -> Option<Jwk> {
        let s = |k: &str| v.get(k).and_then(Value::as_str);
        if s("use").is_some_and(|u| u != "sig") {
            return None;
        }
        let bytes = |k: &str| s(k).and_then(b64url_decode);
        let arr32 = |k: &str| bytes(k).and_then(|b| <[u8; 32]>::try_from(b).ok());
        let key = match (s("kty")?, s("crv")) {
            ("RSA", _) => {
                let n = bytes("n")?;
                let e = bytes("e")?;
                let lead = |b: &[u8]| b.first() == Some(&0);
                if !(RSA_MIN_BYTES..=RSA_MAX_BYTES).contains(&n.len()) || lead(&n) || e.is_empty() || e.len() > 8 || lead(&e) {
                    return None;
                }
                JwkKey::Rsa { n, e }
            }
            ("EC", Some("P-256")) => JwkKey::P256 { x: arr32("x")?, y: arr32("y")? },
            ("OKP", Some("Ed25519")) => JwkKey::Ed25519 { x: arr32("x")? },
            _ => return None,
        };
        let short = |t: &str| (t.len() <= 256 && !t.chars().any(char::is_control)).then(|| t.to_string());
        Some(Jwk { kid: s("kid").and_then(short), alg: s("alg").and_then(short), key })
    }
}

impl Fuzzable for Jwks {
    const KINDS: &'static [InputKind] = &[InputKind::Jwks];
    type Input<'a> = &'a str;
    fn parse(text: &str) -> Result<Jwks, LoadError> {
        let v: Value = serde_json::from_str(text).map_err(bad)?;
        let Some(keys) = v.get("keys").and_then(Value::as_array) else {
            return Err(LoadError("a JWK Set is {\"keys\": [..]}".into()));
        };
        Ok(Jwks(keys.iter().take(MAX_JWKS).filter_map(Jwk::read).collect()))
    }
}

/// PEM text (a TLS certificate chain or key, `gay-server --tls`): each
/// `-----BEGIN LABEL-----` .. `-----END LABEL-----` block's label and DER
/// bytes, in order. Text outside blocks is skipped, as OpenSSL does.
#[derive(Debug, Clone, PartialEq)]
pub struct Pem(pub Vec<(String, Vec<u8>)>);

/// Standard base64 with padding, as PEM bodies are. Written here rather than
/// taken from the base64 crate to keep load.rs on serde alone.
pub(super) fn pem_base64(text: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    }
    let b = text.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for (i, q) in b.chunks(4).enumerate() {
        let last = i + 1 == b.len() / 4;
        let pad = q.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for &c in q.iter().take(4 - pad) {
            n = n << 6 | val(c)?;
        }
        n <<= 6 * pad as u32;
        // Bits past the data must be zero, as a strict decoder requires.
        if pad == 1 && n & 0xff != 0 || pad == 2 && n & 0xffff != 0 {
            return None;
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend(bytes.iter().take(3 - pad));
    }
    Some(out)
}

/// The most blocks one PEM file may hold (a long chain is a handful).
const MAX_PEM_BLOCKS: usize = 64;

impl Fuzzable for Pem {
    const KINDS: &'static [InputKind] = &[InputKind::TlsPem];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<Pem, LoadError> {
        let text = std::str::from_utf8(bytes).map_err(|_| LoadError("a PEM file is text".into()))?;
        let mut out = Vec::new();
        let mut open: Option<(String, String)> = None;
        for line in text.lines() {
            let line = line.trim();
            match &mut open {
                None => {
                    if let Some(label) = line.strip_prefix("-----BEGIN ").and_then(|l| l.strip_suffix("-----")) {
                        open = Some((label.to_string(), String::new()));
                    }
                }
                Some((label, body)) => {
                    if let Some(end) = line.strip_prefix("-----END ").and_then(|l| l.strip_suffix("-----")) {
                        if end != label {
                            return Err(LoadError(format!("PEM: BEGIN {label} ends with END {end}")));
                        }
                        let der = pem_base64(body).ok_or_else(|| LoadError(format!("PEM {label}: bad base64")))?;
                        if out.len() >= MAX_PEM_BLOCKS {
                            return Err(LoadError(format!("PEM: more than {MAX_PEM_BLOCKS} blocks")));
                        }
                        out.push((std::mem::take(label), der));
                        open = None;
                    } else if !line.contains(':') {
                        // Headers such as Proc-Type: are old-style encryption, which isn't read.
                        body.push_str(line);
                    } else {
                        return Err(LoadError(format!("PEM {label}: encrypted keys aren't read (decrypt it first)")));
                    }
                }
            }
        }
        if let Some((label, _)) = open {
            return Err(LoadError(format!("PEM: BEGIN {label} has no END")));
        }
        if out.is_empty() {
            return Err(LoadError("no PEM blocks (-----BEGIN ...-----)".into()));
        }
        Ok(Pem(out))
    }
}
