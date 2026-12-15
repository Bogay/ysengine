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

#[test]
fn an_asset_packs_top_yaml_files_come_as_data() {
    let cart = check(include_bytes!("../../../examples/server/cart-shelf/test/note.gay"), None);
    assert_eq!(cart["ok"], true, "{cart}");
    assert_eq!(cart["kind"], "assets");
    assert_eq!(cart["yaml"]["cart.yaml"]["scene"], "note");
    assert_eq!(cart["yaml"]["cart.yaml"]["title"], "A note for Ann");
    // Only the top's YAML, plugin.yaml aside: the scene stays in the package.
    assert_eq!(cart["yaml"].as_object().unwrap().len(), 1, "{cart}");
    assert_eq!(cart["paths"], json!(["assets/paper.png", "cart.yaml", "plugin.yaml", "scenes/note.yaml"]));
    let plain = check(include_bytes!("../../../examples/server/cart-shelf/test/plain.gay"), None);
    assert_eq!(plain["yaml"], json!({}));
    assert_eq!(check(TRAIL, None)["paths"].as_array().map(|p| p.iter().all(|p| !p.as_str().unwrap().starts_with(".gay/"))), Some(true));
}

#[test]
fn a_game_package_says_what_it_is() {
    let hop: &[u8] = include_bytes!("../../../examples/server/cart-shelf/test/hop.gay");
    let a = check(hop, None);
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!((a["kind"].as_str(), a["name"].as_str(), a["version"].as_str()), (Some("game"), Some("hop"), Some("1.0.0")));
    assert_eq!(a["game"]["title"], "Hop");
    assert_eq!(a["description"], "A square that hops when you press space.");
    assert_eq!((a["id"].as_str(), a["owner"].as_str()), (Some("example.org/hop"), Some("example.org")));
    assert_eq!(a["paths"], json!(["main.ys"]));
    // Signed with the test key: checked against the owner's document.
    let v = check(hop, Some(&doc(TEST_KEY)));
    assert_eq!(v["signed"]["verified"], true, "{v}");
    assert_eq!(check(hop, Some(&doc("z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK")))["ok"], false);
}
