//! The tui plugin (crates/gay-tui) called from YS: a ui written the way a
//! game writes one, drawn into a grid and read back as text.
#![cfg(feature = "tui")]

use serde_json::json;
use ysc_host::Instance;

#[test]
fn a_ui_in_ys() {
    let mut i = Instance::new();
    let src = r#"!ys-0
defn ui(s)::
  rows: [1, fill]
  children:
  - paragraph:: "Items: $(count(s.items))"
  - list:: s.items
    selected:: s.sel
    symbol: '> '
    highlight: {fg: black, bg: yellow}
    block: {borders: all, border-type: rounded, title: Bag}

g =: tui-buffer(ui({"items" ["sword" "shield" "potion"] "sel" 2}) {"cols" 14 "rows" 6})
=>: tui-text(g)
"#;
    let out = i.eval(src).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        out,
        json!(
            "Items: 3\n╭Bag─────────╮\n│  sword     │\n│  shield    │\n│> potion    │\n╰────────────╯"
        )
    );
}

#[test]
fn errors_come_out_as_ys_errors() {
    let mut i = Instance::new();
    let e = i
        .eval(
            r#"!ys-0
=>: tui-buffer({"paragraph" "x" "wrap" "yes"} {"cols" 4 "rows" 1})
"#,
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("tui-buffer: ui.wrap must be one of trim"), "{e}");
}
