//! Who signed a package: owners' DID documents, signing keys and signatures.

use super::USAGE;
use anyhow::{anyhow, bail, Result};
use gay_formats::load::load;
use gay_formats::package::{self, Entry, Files};
use gay_formats::plugin_manifest;
use serde_json::{Map, Value};

/// The lock keys that say who signed a package: its owner's DID and the
/// key it signed with (multibase).
pub(super) const OWNER_KEYS: &[&str] = &["owner", "key"];

/// `owner_of`'s answer as lock keys.
pub(super) fn owner_extra(owner: Option<(String, String)>) -> Map<String, Value> {
    let mut m = Map::new();
    if let Some((did, key)) = owner {
        m.insert("owner".into(), did.into());
        m.insert("key".into(), key.into());
    }
    m
}

/// `extra` with the owner keys of `owner` in place of its own.
pub(super) fn with_owner(extra: &Map<String, Value>, owner: Map<String, Value>) -> Map<String, Value> {
    let mut m: Map<String, Value> = extra.iter().filter(|(k, _)| !OWNER_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    m.extend(owner);
    m
}

/// Who signed the package `name` (its files and `.gay/signature.json`, if
/// it has one): its owner's DID and key, checked against the DID document
/// the owner's domain serves. An unsigned package is None; a signature
/// that doesn't check out is the error.
pub(super) fn owner_of(name: &str, files: &Files, signature: Option<&[u8]>) -> Result<Option<(String, String)>> {
    let Some(bytes) = signature else { return Ok(None) };
    let at = |e: String| anyhow!("{name}: {e}");
    let gay_formats::load::Json(v) = load::<gay_formats::load::Json>(bytes).map_err(|e| at(format!("{}: {e}", package::SIGNATURE)))?;
    let s = package::signature_from(&v).map_err(at)?;
    let m = files.iter().find(|(p, _)| p == plugin_manifest::FILE).and_then(|(_, b)| std::str::from_utf8(b).ok()).and_then(|t| plugin_manifest::parse(name, t).ok());
    let field = |k: &str| m.as_ref().and_then(|m| m.get(k)).and_then(Value::as_str).map(str::to_string);
    let (id, version) = (field("id"), field("version"));
    let doc = did_document(&s.did)?;
    let key = package::verify_signature(&s, id.as_deref(), version.as_deref(), &package::tree_hash(files), &doc).map_err(at)?;
    println!("{name}: signed by {} ({})", s.did, s.key);
    Ok(Some((s.did, key)))
}

/// A package that was signed stays signed by the same owner: a new version
/// from someone else, or unsigned, is refused (`pkg remove` it first to
/// take another's). A new key of the same owner is a warning.
pub(super) fn same_owner(name: &str, old: &Entry, new: &Entry) -> Result<()> {
    let get = |e: &Entry, k: &str| e.extra.get(k).and_then(Value::as_str).map(str::to_string);
    let Some(was) = get(old, "owner") else { return Ok(()) };
    match get(new, "owner") {
        None => bail!("{name} was signed by {was}, but this version isn't signed: it may not be theirs (`gay pkg remove {name}` first to take it anyway)"),
        Some(now) if now != was => bail!("{name} was signed by {was}, but this version by {now}: it isn't the same owner's (`gay pkg remove {name}` first to take it anyway)"),
        Some(_) => {}
    }
    if get(old, "key") != get(new, "key") {
        eprintln!("warning: {name}: {was} signs with a new key now ({}); check that they changed it", get(new, "key").unwrap_or_default());
    }
    Ok(())
}

/// The DID document of `did` (`did:web:<domain>`): `https://<domain>/.well-known/did.json`.
/// `GAY_DID_WEB` names another server to ask, as `<it>/<domain>/did.json` (tests, mirrors).
pub fn did_document(did: &str) -> Result<Value> {
    did_document_within(did, std::time::Duration::from_secs(60))
}

/// [`did_document`], given at most `timeout` (a game package update has only
/// what its request's timeout left, src/pack_delta.rs).
pub fn did_document_within(did: &str, timeout: std::time::Duration) -> Result<Value> {
    crate::did::fetch_did_document(did, timeout)
}

/// The key `domain` signs packages with: `GAY_SIGNING_KEY` (its 32-byte
/// seed, base64url), else the one `pkg key new` kept in the OS keychain.
pub(crate) fn signing_key(domain: &str) -> Result<ed25519_dalek::SigningKey> {
    use base64::Engine as _;
    let seed = match crate::did::signing_key_env() {
        Some(k) => k.trim().to_string(),
        None => {
            let keys = gay_desktop::secrets::os_keys().map_err(|e| anyhow!("no signing key: set GAY_SIGNING_KEY (the OS keychain can't be reached: {e})"))?;
            match keys.get(&key_id(domain)) {
                Ok(Some(k)) => k,
                Ok(None) => bail!("no signing key for {domain}: run `gay pkg key new {domain}` (or set GAY_SIGNING_KEY)"),
                Err(e) => bail!("the OS keychain: {e} (or set GAY_SIGNING_KEY)"),
            }
        }
    };
    let b = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(seed.trim_end_matches('=')).map_err(|_| anyhow!("the signing key is not base64url"))?;
    let b: [u8; 32] = b.try_into().map_err(|_| anyhow!("the signing key should be 32 bytes"))?;
    Ok(ed25519_dalek::SigningKey::from_bytes(&b))
}

/// The keychain entry of `domain`'s signing key.
fn key_id(domain: &str) -> String {
    format!("signing {}", package::did_of(domain))
}

/// The owner's signature on a yank of `id` `version` (`yanked` false: put
/// it back), now: the body a registry takes ([`package::yank_message`]).
pub(super) fn yank_signature(domain: &str, id: &str, version: &str, yanked: bool) -> Result<Value> {
    use base64::Engine as _;
    use ed25519_dalek::Signer;
    let key = signing_key(domain)?;
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let sig = key.sign(&package::yank_message(id, version, yanked, time));
    let did = package::did_of(domain);
    Ok(serde_json::json!({"yanked": yanked, "time": time, "key": format!("{did}#{}", package::KEY_FRAGMENT), "did": did, "sig": base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sig.to_bytes())}))
}

/// `pkg key new <domain>` makes a signing key and keeps it in the OS
/// keychain; `pkg key show <domain>` prints the DID document to publish.
pub(super) fn key_cmd(args: &[String], force: bool) -> Result<()> {
    use base64::Engine as _;
    let (what, domain) = match args {
        [w, d] => (w.as_str(), d.as_str()),
        _ => bail!("pkg key new|show <domain>\n{USAGE}"),
    };
    plugin_manifest::parse_id(&format!("{domain}/x")).map_err(|_| anyhow!("{domain:?} is not a domain, such as bogay.dev or you.github.io"))?;
    if what == "new" {
        let keys = gay_desktop::secrets::os_keys().map_err(|e| anyhow!("the OS keychain can't be reached: {e}"))?;
        if matches!(keys.get(&key_id(domain)), Ok(Some(_))) && !force {
            bail!("{domain} has a signing key already: give --force to replace it (packages signed with the old one then need the old DID document)");
        }
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|e| anyhow!("no randomness: {e}"))?;
        keys.set(&key_id(domain), &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(seed)).map_err(|e| anyhow!("the OS keychain: {e}"))?;
        eprintln!("kept a new signing key for {domain} in the OS keychain; publish this as https://{domain}/.well-known/did.json:");
    } else if what != "show" {
        bail!("pkg key: new or show, not {what}\n{USAGE}");
    }
    let pk = signing_key(domain)?.verifying_key().to_bytes();
    println!("{}", serde_json::to_string_pretty(&package::did_document(domain, &pk))?);
    Ok(())
}
