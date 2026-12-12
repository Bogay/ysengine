//! package-check (the registry's publish): a .gay checked as gay pkg does.
//! The flows over HTTP are in tests/server/registry.e2e.mjs.

use serde_json::json;
use gay_server_core::gaypkg::check;

const TRAIL: &[u8] = include_bytes!("../../../examples/server/registry/test/trail-1.0.0.gay");

#[test]
fn a_package_says_what_it_is() {
    let a = check(TRAIL, None);
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a["name"], "trail");
    assert_eq!(a["version"], "1.0.0");
    assert_eq!(a["kind"], "ys");
    assert_eq!(a["engine"], "0.3");
    assert!(a["size"].as_u64().unwrap() > 0); // its files, unpacked
    assert!(a["hash"].as_str().unwrap().starts_with("sha256-"));
    // Its owner and signature, read but not checked without a DID document.
    assert_eq!((a["id"].as_str(), a["owner"].as_str()), (Some("example.org/trail"), Some("example.org")));
    assert_eq!(a["signed"], json!({"did": "did:web:example.org", "key": "did:web:example.org#gay-1"}));
}

/// example.org's DID document with `key` (the test key: a seed of 32 sevens).
fn doc(key: &str) -> serde_json::Value {
    json!({
        "id": "did:web:example.org",
        "verificationMethod": [{"id": "did:web:example.org#gay-1", "type": "Multikey", "controller": "did:web:example.org", "publicKeyMultibase": key}],
        "assertionMethod": ["did:web:example.org#gay-1"],
    })
}

const TEST_KEY: &str = "z6MkvDqGT54cXesYGvABpF1UapVNwjCqRcafi4Px6Thv5T3Z";

#[test]
fn a_signature_is_checked_against_the_owners_did_document() {
    let a = check(TRAIL, Some(&doc(TEST_KEY)));
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a["signed"]["verified"], true);
    assert_eq!(a["signed"]["multibase"], TEST_KEY);
    // Another key in the document: refused.
    let other = "z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";
    let a = check(TRAIL, Some(&doc(other)));
    assert_eq!(a["ok"], false, "{a}");
    // A key the document doesn't name for assertions: refused.
    let mut d = doc(TEST_KEY);
    d["assertionMethod"] = json!([]);
    assert_eq!(check(TRAIL, Some(&d))["ok"], false);
}

#[test]
fn anything_else_is_refused() {
    for bytes in [&b""[..], b"hello", &TRAIL[..TRAIL.len() / 2]] {
        let a = check(bytes, None);
        assert_eq!(a["ok"], false, "{a}");
        assert!(a["error"].is_string());
    }
    // A zip without the .gay comment is not a package either.
    let mut other = TRAIL.to_vec();
    let n = other.len();
    other[n - 1] ^= 0x20;
    assert_eq!(check(&other, None)["ok"], false);
}
