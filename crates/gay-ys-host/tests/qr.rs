//! The QR plugin (crates/gay-qr) called from YS, as a game calls it.
#![cfg(feature = "qr")]

use gay_ys_host::Instance;

#[test]
fn a_game_gets_a_code_and_reads_none_in_what_is_no_picture() {
    let mut i = Instance::new();
    let src = r#"!ys-0
code =: qr-encode("HELLO" "high")
=>: vector(code.size code.version count(code.rows) subs(first(code.rows) 0 8) qr-read([1 2 3]))
"#;
    let out = i.eval(src).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(out, serde_json::json!([21, 1, 21, "#######.", null]));
}
