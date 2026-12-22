//! Release statements, `gay-release/1` (docs/release-statements.md): what a
//! game's owner says about its versions (which there are, where to get
//! them, which are yanked), signed with the owner's key, so that a shelf or
//! a mirror can pass the statement on but not change it.
//!
//! The file is `{"format" "gay-release/1" "statement" text "key" k "sig"
//! s}`. `statement` is JSON as text: the signature is over its bytes, so no
//! one has to write JSON the same way to check it. This module reads and
//! checks the file; fetching it, the key to check it with and the sequence
//! number seen last are the engine's (crates/gay-packages/src/release.rs).

use serde_json::{json, Value};

/// The file's `format`.
pub const FORMAT: &str = "gay-release/1";

/// The most bytes a statement may have.
pub const MAX_STATEMENT: usize = 256 << 10;

/// What the owner's key signs: `gay-release 1\n` and the statement's bytes.
pub fn message(statement: &str) -> Vec<u8> {
    let mut m = b"gay-release 1\n".to_vec();
    m.extend_from_slice(statement.as_bytes());
    m
}

/// A release file: the statement as signed, the key's id in the owner's
/// DID document (`did:web:<domain>#gay-1`) and the signature.
#[derive(Debug, Clone, PartialEq)]
pub struct Signed {
    pub statement: String,
    pub key: String,
    pub sig: Vec<u8>,
}

/// What a statement says, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    /// The game's id, `<domain>/<name>`.
    pub id: String,
    /// Its owner, `did:web:<domain>`.
    pub did: String,
    /// When it was signed (Unix seconds): a later statement has a larger one.
    pub seq: u64,
    /// Until when it may be used (Unix seconds).
    pub expires: u64,
    /// The whole statement, as the game gets it.
    pub value: Value,
}

/// Read a release file's data.
pub fn read(doc: &Value) -> Result<Signed, String> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;
    if doc.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(format!("not a release statement (format should be {FORMAT}, a newer engine may read this one)"));
    }
    let t = |k: &str| doc.get(k).and_then(Value::as_str).ok_or_else(|| format!("the release statement's {k} is missing"));
    let statement = t("statement")?.to_string();
    if statement.len() > MAX_STATEMENT {
        return Err(format!("the release statement is more than {MAX_STATEMENT} bytes"));
    }
    let sig = URL_SAFE_NO_PAD.decode(t("sig")?).map_err(|_| "the release statement's sig is not base64url".to_string())?;
    Ok(Signed { statement, key: t("key")?.to_string(), sig })
}

/// The release file for `statement`, signed (`sig`) with the key `key`.
pub fn file(statement: &str, key: &str, sig: &[u8]) -> Value {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;
    json!({"format": FORMAT, "statement": statement, "key": key, "sig": URL_SAFE_NO_PAD.encode(sig)})
}

/// Check what a statement says: its id names its owner, its numbers are
/// numbers, and each release has a version and either a hash or `yanked`.
/// The optional keys have their types too, so that a hub can read another
/// person's statement without looking.
pub fn statement(s: &Signed) -> Result<Statement, String> {
    let crate::load::Json(value) = crate::load::load::<crate::load::Json>(s.statement.as_bytes()).map_err(|e| format!("the release statement: {e}"))?;
    let t = |k: &str| value.get(k).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("the release statement's {k} is missing"));
    let n = |k: &str| value.get(k).and_then(Value::as_u64).ok_or_else(|| format!("the release statement's {k} should be Unix seconds"));
    let (id, did) = (t("id")?, t("did")?);
    let (domain, _) = crate::plugin_manifest::parse_id(&id).map_err(|e| format!("the release statement: {e}"))?;
    if did != crate::package::did_of(&domain) {
        return Err(format!("the release statement of {id} is by {did}, not by its owner {}", crate::package::did_of(&domain)));
    }
    if !s.key.starts_with(&format!("{did}#")) {
        return Err(format!("the release statement's key {} is not one of {did}'s", s.key));
    }
    let releases = value.get("releases").and_then(Value::as_array).ok_or("the release statement's releases should be a list")?;
    for r in releases {
        let version = r.get("version").and_then(Value::as_str).ok_or("each release needs a version")?;
        let hash = r.get("hash").and_then(Value::as_str);
        let yanked = r.get("yanked").and_then(Value::as_bool).unwrap_or(false);
        if !yanked && !hash.is_some_and(|h| h.starts_with("sha256-")) {
            return Err(format!("release {version} needs its package's hash (sha256-...) or yanked: true"));
        }
        let texts = |v: Option<&Value>| v.is_none_or(|v| v.as_array().is_some_and(|a| a.iter().all(Value::is_string)));
        let wants = r.get("wants");
        if !texts(r.get("urls")) || !wants.is_none_or(Value::is_object) || !["http", "relay", "shared"].iter().all(|k| texts(wants.and_then(|w| w.get(k)))) {
            return Err(format!("release {version}: urls and wants' http, relay and shared should be lists of texts"));
        }
        if !r.get("migrates-from").is_none_or(Value::is_string) {
            return Err(format!("release {version}: migrates-from should be a version in quotes"));
        }
    }
    Ok(Statement { id, did, seq: n("seq")?, expires: n("expires")?, value })
}

/// Check the signature with the owner's public key `pk`.
pub fn verify(s: &Signed, pk: &[u8; 32]) -> Result<(), String> {
    let vk = ed25519_dalek::VerifyingKey::from_bytes(pk).map_err(|_| "not an Ed25519 key".to_string())?;
    let sig = ed25519_dalek::Signature::from_slice(&s.sig).map_err(|_| "not an Ed25519 signature".to_string())?;
    vk.verify_strict(&message(&s.statement), &sig).map_err(|_| "the release statement's signature doesn't match the key".to_string())
}

/// May statement `seq` (whose text hashes to `sha`) be used, after `last`
/// (the sequence number and hash seen last for this game, if any)? An older
/// one, or another one with the same number, is refused, so that no one
/// passing statements on can bring back an old one to hide a newer one.
pub fn after(last: Option<(u64, &str)>, seq: u64, sha: &str) -> Result<(), String> {
    match last {
        Some((n, _)) if seq < n => Err(format!("the release statement is older (seq {seq}) than one already seen here ({n})")),
        Some((n, h)) if seq == n && h != sha => Err(format!("the release statement has the same seq ({seq}) as another one already seen here")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::Signer;

    fn signed(statement: &Value, key: &ed25519_dalek::SigningKey) -> Value {
        let text = statement.to_string();
        file(&text, "did:web:example.org#gay-1", &key.sign(&message(&text)).to_bytes())
    }

    #[test]
    fn a_statement_is_read_and_checked() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let pk = key.verifying_key().to_bytes();
        let st = json!({"id": "example.org/farm", "did": "did:web:example.org", "seq": 100, "expires": 200,
            "releases": [{"version": "1.1.0", "hash": "sha256-a"}, {"version": "1.0.1", "yanked": true}]});
        let s = read(&signed(&st, &key)).unwrap();
        let checked = statement(&s).unwrap();
        assert_eq!((checked.id.as_str(), checked.seq, checked.expires), ("example.org/farm", 100, 200));
        verify(&s, &pk).unwrap();
        assert!(verify(&s, &ed25519_dalek::SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes()).is_err());
        // One changed byte of the statement: not its signature.
        let mut changed = s.clone();
        changed.statement = changed.statement.replace("1.1.0", "1.1.1");
        assert!(verify(&changed, &pk).is_err());
        // Its owner only.
        let other = json!({"id": "example.org/farm", "did": "did:web:evil.example", "seq": 1, "expires": 2, "releases": []});
        assert!(statement(&read(&signed(&other, &key)).unwrap()).unwrap_err().contains("not by its owner"));
        let no_hash = json!({"id": "example.org/farm", "did": "did:web:example.org", "seq": 1, "expires": 2, "releases": [{"version": "1.0.0"}]});
        assert!(statement(&read(&signed(&no_hash, &key)).unwrap()).unwrap_err().contains("hash"));
        for (k, v) in [("urls", json!("a.gay")), ("wants", json!([])), ("wants", json!({"http": 5})), ("wants", json!({"shared": [1]})), ("migrates-from", json!(1.0))] {
            let mut bad = json!({"id": "example.org/farm", "did": "did:web:example.org", "seq": 1, "expires": 2, "releases": [{"version": "1.0.0", "hash": "sha256-a"}]});
            bad["releases"][0][k] = v;
            assert!(statement(&read(&signed(&bad, &key)).unwrap()).unwrap_err().contains("should be"), "{bad}");
        }
        assert!(read(&json!({"format": "gay-release/9"})).unwrap_err().contains("format"));
    }

    #[test]
    fn a_statement_only_goes_forward() {
        assert!(after(None, 5, "a").is_ok());
        assert!(after(Some((5, "a")), 5, "a").is_ok(), "the same one again");
        assert!(after(Some((5, "a")), 6, "b").is_ok());
        assert!(after(Some((5, "a")), 4, "c").unwrap_err().contains("older"));
        assert!(after(Some((5, "a")), 5, "b").unwrap_err().contains("same seq"));
    }
}
