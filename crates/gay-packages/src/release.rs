//! `http` `"as" "release"` (docs/release-statements.md): a game's release
//! statement, checked on the request's thread before the game sees it
//! (gay_http's `HttpHooks::release`).
//!
//! The statement must be signed by the key the game's first version that
//! ran here was signed with (`identity.json` in its storage,
//! crates/gay-packages/src/sandbox_storage.rs), so that whoever takes over
//! its domain later can't speak for it; before any version ran, by the key
//! its owner's DID document lists. Its `seq` is kept beside `identity.json`
//! (`release.json`): an older statement, or another one with the same
//! `seq`, is refused, so that a shelf or a mirror passing statements on
//! can't hide a newer one behind an old one.

use crate::sandbox_storage::Storage;
use gay_formats::release;
use serde_json::{json, Value};
use std::path::Path;

/// Where the last statement seen for a game is kept, in its storage.
const SEEN: &str = "release.json";

/// How long the owner's DID document may take, the first time.
const DID_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// How far past this machine's clock a statement may be signed (seconds).
/// One signed far in the future would make every later one look old.
const AHEAD: u64 = 24 * 3600;

/// Held while a statement is compared with the last one seen and kept: a
/// hub asks several shelves at once, each request on a thread of its own.
static KEEPING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The game's answer for an `"as" "release"` response (`answer` is the
/// plain one, `{"ok" "status" "body"}`): `{"ok" true "status" s "release"
/// statement "signer" {"did" "key" "pinned"}}`, or `{"ok" false ... "error"
/// why}`. A response that isn't 2xx is answered as it is. `left` is what is
/// left of the request's timeout, for the owner's DID document.
pub fn check(answer: Value, ask: &gay_http::ReleaseAsk, left: std::time::Duration) -> Value {
    if answer.get("ok") != Some(&Value::Bool(true)) {
        return answer;
    }
    let status = answer.get("status").cloned().unwrap_or(Value::Null);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let checked = crate::sandbox_storage::base()
        .map_err(|e| format!("{e:#}"))
        .and_then(|base| check_at(answer.get("body").unwrap_or(&Value::Null), ask.game.as_deref(), &base, now, &|did| crate::pkg::did_document_within(did, left.min(DID_TIMEOUT)).map_err(|e| format!("{e:#}"))));
    match checked {
        Ok(mut v) => {
            v["status"] = status;
            v
        }
        Err(e) => json!({"ok": false, "status": status, "error": format!("http: the release statement: {e}")}),
    }
}

/// [`check`] of the response body `doc`, about the game `game` if given,
/// with the storage under `base`, at `now` (Unix seconds), asking `did_doc`
/// for an owner's DID document.
pub fn check_at(doc: &Value, game: Option<&str>, base: &Path, now: u64, did_doc: &dyn Fn(&str) -> Result<Value, String>) -> Result<Value, String> {
    let signed = release::read(doc)?;
    let st = release::statement(&signed)?;
    if let Some(g) = game.filter(|g| *g != st.id) {
        return Err(format!("it is about {}, not {g}", st.id));
    }
    if st.expires <= now {
        return Err(format!("it expired (at {}): ask another place for a newer one", st.expires));
    }
    if st.seq > now.saturating_add(AHEAD) {
        return Err(format!("it was signed in the future (seq {}): its owner's clock or this machine's is wrong", st.seq));
    }
    let storage = Storage::of_signer(&st.did, &st.id, base);
    let pinned = storage.pinned_key();
    let key = match &pinned {
        Some(k) => {
            let pk = gay_formats::package::key_from_multibase(k)?;
            release::verify(&signed, &pk).map_err(|_| format!("it isn't signed with the key {} was first signed with here ({k})", st.id))?;
            k.clone()
        }
        None => {
            let d = did_doc(&st.did)?;
            gay_formats::package::verify_did_signed(&d, &st.did, &signed.key, &release::message(&signed.statement), &signed.sig)?
        }
    };
    let sha = gay_formats::package::sha256_hex(signed.statement.as_bytes());
    let _keeping = KEEPING.lock().unwrap_or_else(|e| e.into_inner());
    let seen_file = storage.dir.join(SEEN);
    let seen = std::fs::read_to_string(&seen_file).ok().and_then(|t| gay_formats::load::load::<gay_formats::load::Json>(t.as_bytes()).ok()).map(|j| j.0);
    let last = seen.as_ref().and_then(|s| Some((s.get("seq")?.as_u64()?, s.get("sha256")?.as_str()?)));
    release::after(last, st.seq, &sha)?;
    if last.map(|l| l.0) != Some(st.seq) {
        gay_core::files::write_atomic(&seen_file, json!({"id": st.id, "seq": st.seq, "sha256": sha}).to_string().as_bytes()).map_err(|e| format!("writing {}: {e}", seen_file.display()))?;
    }
    Ok(json!({"ok": true, "release": st.value, "signer": {"did": st.did, "key": key, "pinned": pinned.is_some()}, "now": now}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::Signer;

    fn signed(st: &Value, seed: u8) -> Value {
        let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let text = st.to_string();
        release::file(&text, "did:web:example.org#gay-1", &key.sign(&release::message(&text)).to_bytes())
    }

    fn statement(seq: u64) -> Value {
        json!({"id": "example.org/farm", "did": "did:web:example.org", "seq": seq, "expires": 1000,
               "releases": [{"version": "1.1.0", "hash": "sha256-a", "urls": ["farm-1.1.0.gay"]}]})
    }

    #[test]
    fn a_statement_is_checked_by_the_pinned_key_and_only_goes_forward() {
        let base = std::env::temp_dir().join(format!("gay-release-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let pk = |seed: u8| ed25519_dalek::SigningKey::from_bytes(&[seed; 32]).verifying_key().to_bytes();
        let doc_of = |seed: u8| move |did: &str| -> Result<Value, String> {
            assert_eq!(did, "did:web:example.org");
            Ok(gay_formats::package::did_document("example.org", &pk(seed)))
        };
        // Nothing ran yet: the DID document's key.
        let v = check_at(&signed(&statement(10), 7), Some("example.org/farm"), &base, 500, &doc_of(7)).unwrap();
        assert_eq!(v["release"]["releases"][0]["version"], "1.1.0");
        assert_eq!(v["signer"]["pinned"], false);
        assert!(check_at(&signed(&statement(11), 8), None, &base, 500, &doc_of(7)).unwrap_err().contains("doesn't match"));
        // About another game, or expired.
        assert!(check_at(&signed(&statement(12), 7), Some("example.org/barn"), &base, 500, &doc_of(7)).unwrap_err().contains("not example.org/barn"));
        assert!(check_at(&signed(&statement(12), 7), None, &base, 1000, &doc_of(7)).unwrap_err().contains("expired"));
        assert!(check_at(&signed(&statement(500 + AHEAD + 1), 7), None, &base, 500, &|_: &str| Err("not asked".into())).unwrap_err().contains("in the future"));
        // Older than the one seen: refused; the same one again: fine.
        assert!(check_at(&signed(&statement(9), 7), None, &base, 500, &doc_of(7)).unwrap_err().contains("older"));
        check_at(&signed(&statement(10), 7), None, &base, 500, &doc_of(7)).unwrap();
        let mut other = statement(10);
        other["releases"][0]["version"] = json!("1.1.1");
        assert!(check_at(&signed(&other, 7), None, &base, 500, &doc_of(7)).unwrap_err().contains("same seq"));
        // A version ran: its key, pinned, wins over what the DID document
        // says now (a domain that changed hands).
        let storage = Storage::of_signer("did:web:example.org", "example.org/farm", &base);
        std::fs::write(storage.dir.join("identity.json"), json!({"key": gay_formats::package::multibase_key(&pk(7)), "version": "1.0.0"}).to_string()).unwrap();
        let e = check_at(&signed(&statement(20), 8), None, &base, 500, &doc_of(8)).unwrap_err();
        assert!(e.contains("first signed with"), "{e}");
        let v = check_at(&signed(&statement(20), 7), None, &base, 500, &|_: &str| Err("not asked".into())).unwrap();
        assert_eq!(v["signer"]["pinned"], true);
        let _ = std::fs::remove_dir_all(&base);
    }
}
