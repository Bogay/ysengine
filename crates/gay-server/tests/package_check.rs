//! package-check (the registry's publish): a .gay checked as gay-engine pkg does.
//! The flows over HTTP are in backend/registry/e2e.mjs.

use ys_server_core::gaypkg::check;

const TRAIL: &[u8] = include_bytes!("../../../backend/registry/test/trail-1.0.0.gay");

#[test]
fn a_package_says_what_it_is() {
    let a = check(TRAIL);
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a["name"], "trail");
    assert_eq!(a["version"], "1.0.0");
    assert_eq!(a["kind"], "ys");
    assert_eq!(a["engine"], "0.3");
    assert!(a["size"].as_u64().unwrap() > 0); // its files, unpacked
    assert!(a["hash"].as_str().unwrap().starts_with("sha256-"));
}

#[test]
fn anything_else_is_refused() {
    for bytes in [&b""[..], b"hello", &TRAIL[..TRAIL.len() / 2]] {
        let a = check(bytes);
        assert_eq!(a["ok"], false, "{a}");
        assert!(a["error"].is_string());
    }
    // A zip without the .gay comment is not a package either.
    let mut other = TRAIL.to_vec();
    let n = other.len();
    other[n - 1] ^= 0x20;
    assert_eq!(check(&other)["ok"], false);
}
