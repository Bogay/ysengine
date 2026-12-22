//! Signing a JWT with an RSA private key (RS256), as a GitHub App proves who
//! it is. The key is the PEM file the service gives you, as text. Checking
//! such tokens is [`crate::oidc`]'s job; a login token of our own is signed
//! with an [`crate::auth`] key instead.

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::traits::{PrivateKeyParts, PublicKeyParts};
use rsa::{rand_core, Pkcs1v15Sign, RsaPrivateKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// The smallest key RFC 7518 lets RS256 use.
const MIN_BITS: usize = 2048;

/// Is this key text a PEM file, rather than a key as `gay token keygen` makes?
pub fn is_pem(key: &str) -> bool {
    key.trim_start().starts_with("-----BEGIN ")
}

/// Read a PEM private key: PKCS#1 (`RSA PRIVATE KEY`, what GitHub gives) or
/// PKCS#8 (`PRIVATE KEY`). An environment variable that can't hold lines may
/// write each line break as `\n`.
fn parse(pem: &str) -> Result<RsaPrivateKey, String> {
    let pem = pem.trim().replace("\\n", "\n");
    let key = if pem.starts_with("-----BEGIN RSA PRIVATE KEY-----") {
        RsaPrivateKey::from_pkcs1_pem(&pem).ok()
    } else if pem.starts_with("-----BEGIN PRIVATE KEY-----") {
        RsaPrivateKey::from_pkcs8_pem(&pem).ok()
    } else {
        return Err("a PEM key is an RSA PRIVATE KEY or a PRIVATE KEY without a password".into());
    };
    // Why it failed could quote the key, so say only that it did.
    let key = key.ok_or("the PEM key is not a whole RSA private key")?;
    let bits = key.n().bits();
    if bits < MIN_BITS {
        return Err(format!("the RSA key has {bits} bits; RS256 wants {MIN_BITS} or more"));
    }
    Ok(key)
}

/// `claims` as a JWT signed with a PEM key.
pub fn sign_jwt(pem: &str, claims: &Value) -> Result<String, String> {
    let key = parse(pem)?;
    let body = format!("{}.{}", B64.encode(json!({"alg": "RS256", "typ": "JWT"}).to_string()), B64.encode(claims.to_string()));
    let hash = Sha256::digest(body.as_bytes());
    let mut rng = Blinding::new(&key, &hash);
    let sig = key.sign_with_rng(&mut rng, Pkcs1v15Sign::new::<Sha256>(), &hash).map_err(|_| "the RSA key can't sign")?;
    Ok(format!("{body}.{}", B64.encode(sig)))
}

/// The numbers that blind a signature, so how long it takes says nothing of
/// the key. Hashed from the key and the message (as RFC 6979 picks ECDSA's),
/// so signing needs no random source from the host. They don't change the
/// signature, which RS256 fixes for a key and a message.
struct Blinding {
    seed: [u8; 32],
    block: u64,
}

impl Blinding {
    fn new(key: &RsaPrivateKey, hash: &[u8]) -> Blinding {
        let seed = Sha256::new().chain_update(key.d().to_bytes_be()).chain_update(hash).finalize().into();
        Blinding { seed, block: 0 }
    }
}

impl rand_core::RngCore for Blinding {
    fn next_u32(&mut self) -> u32 {
        rand_core::impls::next_u32_via_fill(self)
    }

    fn next_u64(&mut self) -> u64 {
        rand_core::impls::next_u64_via_fill(self)
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        for out in dest.chunks_mut(32) {
            let b = Sha256::new().chain_update(self.seed).chain_update(self.block.to_be_bytes()).finalize();
            self.block += 1;
            out.copy_from_slice(&b[..out.len()]);
        }
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand_core::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

impl rand_core::CryptoRng for Blinding {}

#[cfg(test)]
mod tests {
    use super::*;

    // Made with openssl for these tests, used nowhere else.
    const PKCS1: &str = include_str!("../tests/rs256/pkcs1.pem");
    const PKCS8: &str = include_str!("../tests/rs256/pkcs8.pem");
    const SMALL: &str = include_str!("../tests/rs256/small.pem");

    #[test]
    fn signs_as_openssl_does() {
        let claims = json!({"iss": "12345", "iat": 1000, "exp": 1600});
        let t = sign_jwt(PKCS1, &claims).unwrap();
        // `openssl dgst -sha256 -sign pkcs1.pem` over the same header and claims.
        assert_eq!(t, include_str!("../tests/rs256/token.txt").trim());
        for key in [PKCS8.to_string(), PKCS1.replace('\n', "\\n"), format!("\n{PKCS1}\n")] {
            assert!(is_pem(&key));
            assert_eq!(sign_jwt(&key, &claims).unwrap(), t);
        }
    }

    #[test]
    fn bad_keys_say_why_and_never_show_the_key() {
        let half = &PKCS1[..PKCS1.len() / 2];
        for (key, why) in [
            (SMALL, "has 1024 bits"),
            (half, "not a whole RSA private key"),
            ("-----BEGIN PUBLIC KEY-----\nabc", "is an RSA PRIVATE KEY"),
            ("-----BEGIN ENCRYPTED PRIVATE KEY-----\nabc", "without a password"),
        ] {
            let e = sign_jwt(key, &json!({})).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        assert!(!is_pem("hs256:0123456789abcdef0123456789abcdef"));
    }
}
