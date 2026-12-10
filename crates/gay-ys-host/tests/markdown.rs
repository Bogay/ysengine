//! The markdown plugin (crates/gay-markdown) called from YS, as a notes app
//! calls it: positions are in characters, as YS strings count them.
#![cfg(feature = "markdown")]

use serde_json::json;
use gay_ys_host::Instance;

#[test]
fn a_note_in_ys() {
    let mut i = Instance::new();
    let src = r##"!ys-0
note =: "# 茶\n\n- [ ] buy **綠茶**\n"
doc =: md-parse(note)
hits =: md-search({"tea" note "x" "no"} "綠茶")
hit =: hits.0.hits.0
ln =: nth(lines(note) (hit.line - 1))
=>: vector(doc.blocks.1.task doc.blocks.1.spans.1 doc.outline.0.text subs(ln hit.col (hit.col + hit.len)) md-words(note).words)
"##;
    let out = i.eval(src).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(out, json!([false, {"text": "綠茶", "b": true}, "茶", "綠茶", 4]));
}

#[test]
fn errors_come_out_as_ys_errors() {
    let mut i = Instance::new();
    let e = i.eval("!ys-0\n=>: md-search({\"a\" \"b\"} \"b\" {\"limit\" \"x\"})\n").unwrap_err().to_string();
    assert!(e.contains("md-search: opts \"limit\" wants a number"), "{e}");
}
