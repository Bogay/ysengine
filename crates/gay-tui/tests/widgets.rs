//! The rest of the widgets, as text.

use gay_plugin::NativePlugin;
use gay_tui::Tui;
use serde_json::{Value as Json, json};
use ysc::eval::{Flow, R};
use ysc::value::{Value, from_json};

fn call(name: &str, args: &[Value]) -> R<Value> {
    (Tui.functions().iter().find(|f| f.name == name).unwrap().f)(args)
}

fn message(e: Flow) -> String {
    match e {
        Flow::Throw(t) => ysc::core::ex_message(&t.value),
        Flow::Recur => "recur".into(),
    }
}

fn text(ui: Json, cols: u16, rows: u16) -> String {
    let g = call(
        "tui-buffer",
        &[
            from_json(&ui),
            from_json(&json!({"cols": cols, "rows": rows})),
        ],
    )
    .unwrap_or_else(|e| panic!("{}", message(e)));
    match &call("tui-text", &[g]).unwrap_or_else(|e| panic!("{}", message(e))) {
        Value::Str(s) => s.to_string(),
        _ => panic!(),
    }
}

fn error(ui: Json) -> String {
    match call(
        "tui-buffer",
        &[from_json(&ui), from_json(&json!({"cols": 20, "rows": 5}))],
    ) {
        Ok(_) => panic!("expected an error"),
        Err(e) => message(e),
    }
}

#[test]
fn table() {
    let ui = json!({"table": [["a", "1"], ["b", "2"], {"cells": ["c", "3"], "style": {"bold": true}}], "header": ["name", "n"], "widths": [6, 3], "selected": 1, "symbol": ">"});
    assert_eq!(
        text(ui, 12, 4),
        " name   n\n a      1\n>b      2\n c      3"
    );
    // Without widths, the columns share the space.
    assert_eq!(text(json!({"table": [["a", "b"]]}), 6, 1), "a   b");
    assert!(
        error(json!({"table": [["a"]], "widths": ["wide"]}))
            .contains("ui.widths[0] must be a size")
    );
    assert!(
        error(json!({"table": [{"cell": ["a"]}]})).contains("ui.table[0]: a row has no key `cell`")
    );
}

#[test]
fn tabs_and_gauges() {
    assert_eq!(
        text(
            json!({"tabs": ["One", "Two", "Three"], "selected": 1}),
            20,
            1
        ),
        " One │ Two │ Three"
    );
    assert_eq!(
        text(
            json!({"tabs": ["a", "b"], "divider": "/", "padding": ["[", "]"]}),
            10,
            1
        ),
        "[a]/[b]"
    );
    assert_eq!(
        text(json!({"gauge": 0.5, "label": "half"}), 10, 1),
        "███half"
    );
    // Past 1 is full, not a panic.
    assert_eq!(
        text(json!({"gauge": 7}), 6, 1),
        text(json!({"gauge": 1}), 6, 1)
    );
    assert_eq!(text(json!({"gauge": 1}), 6, 1), "█100%");
    assert_eq!(
        text(json!({"line-gauge": 0.5, "label": "50%"}), 12, 1),
        "50% ────────"
    );
    assert_eq!(
        text(
            json!({"line-gauge": 1, "label": "", "line": "double"}),
            5,
            1
        ),
        " ════"
    );
}

#[test]
fn sparklines_and_bars() {
    assert_eq!(
        text(
            json!({"sparkline": [0, 1, 2, 3, 4, 5, 6, 7, 8], "max": 8}),
            9,
            1
        ),
        " ▁▂▃▄▅▆▇█"
    );
    assert_eq!(
        text(json!({"sparkline": [8, null, 8], "max": 8}), 3, 1),
        "█ █"
    );
    assert_eq!(
        text(
            json!({"bar-chart": [["a", 3], ["b", 5], ["c", 1]], "bar-width": 2, "max": 5}),
            10,
            4
        ),
        "   ██\n▆▆ ██\n3█ 5█ 1▄\na  b  c"
    );
    let grouped = json!({"bar-chart": [{"group": "x", "bars": [{"value": 2, "label": "p"}, {"value": 1}]}], "max": 2});
    assert!(text(grouped, 8, 4).contains('x'));
    assert!(
        error(json!({"bar-chart": [["a", -1]]})).contains("ui.bar-chart[0][1] must be 0 or more")
    );
}

#[test]
fn charts_and_canvases() {
    let ui = json!({"chart": [{"data": [[0, 0], [1, 1], [2, 4]], "type": "line"}], "x-axis": {"bounds": [0, 2]}, "y-axis": {"bounds": [0, 4]}});
    let t = text(ui, 12, 5);
    assert!(t.starts_with("          ⢠⠊") && t.ends_with("⣀⠤⠒⠊⠁"), "{t}");
    let ui = json!({"canvas": [{"line": [0, 0, 10, 10]}, {"label": "hi", "x": 6, "y": 2}], "x-bounds": [0, 10], "y-bounds": [0, 10]});
    assert_eq!(text(ui, 6, 3), "    ⡠⠊\n  ⡠hi\n⡠⠊");
    let ui = json!({"canvas": [{"rect": [0, 0, 3, 3], "color": "red"}], "x-bounds": [0, 3], "y-bounds": [0, 3], "marker": "block"});
    assert_eq!(
        text(ui, 4, 4).lines().filter(|l| l.contains('█')).count(),
        4
    );
    assert!(
        error(json!({"chart": [], "x-axis": {"bounds": [1, 1]}}))
            .contains("ui.x-axis.bounds must be [low high] with low below high")
    );
    assert!(error(json!({"canvas": [{"star": 1}]})).contains("a canvas shape has no key `star`"));
    assert!(error(json!({"canvas": [{"color": "red"}]})).contains("a canvas shape is one of"));
    assert!(
        error(json!({"canvas": [{"line": [0, 0, 1, 1], "rect": [0, 0, 1, 1]}]}))
            .contains("not both line and rect")
    );
    assert!(
        error(json!({"canvas": [{"circle": [0, 0, 1], "x": 3}]}))
            .contains("ui.canvas[0].x: only a label takes x and y")
    );
}

#[test]
fn scrollbars() {
    assert_eq!(
        text(json!({"scrollbar": 2, "length": 10}), 1, 5),
        "▲\n█\n║\n║\n▼"
    );
    assert_eq!(
        text(json!({"scrollbar": 9, "length": 10, "arrows": false}), 1, 3),
        "║\n║\n█"
    );
    assert_eq!(
        text(
            json!({"scrollbar": 0, "length": 4, "orientation": "bottom", "arrows": false}),
            4,
            1
        ),
        "██══"
    );
}

fn grid(ui: Json, cols: u16, rows: u16) -> Json {
    let g = call(
        "tui-buffer",
        &[
            from_json(&ui),
            from_json(&json!({"cols": cols, "rows": rows})),
        ],
    )
    .unwrap_or_else(|e| panic!("{}", message(e)));
    ysc::value::to_json(&g)
}

#[test]
fn cells() {
    let map = json!(["#....#", "#.@..#", "######"]);
    assert_eq!(text(json!({"cells": map}), 6, 3), "#....#\n#.@..#\n######");
    // Each character takes its palette style; a string of digits or a vector of numbers.
    let ui = json!({"cells": map, "styles": ["011110", [0, 1, 2, 1, 1, 0]], "palette": [{"fg": "#102030"}, {"fg": "#405060"}, {"fg": "#ffe08a", "bold": true}]});
    let g = grid(ui, 6, 3);
    let fg = g["fg"].as_array().unwrap();
    assert_eq!(fg[0], json!(0x102030));
    assert_eq!(fg[1], json!(0x405060));
    assert_eq!(fg[6 + 2], json!(0xffe08a));
    assert_eq!(g["mods"][6 + 2], json!(1));
    assert_eq!(g["mods"][6 + 3], json!(0));
    // A row with no styles is style 0.
    assert_eq!(fg[12 + 3], json!(0x102030));
    // Scrolled by [row col], cut to the area; a block goes round it.
    assert_eq!(
        text(json!({"cells": map, "scroll": [1, 2]}), 3, 2),
        "@..\n###"
    );
    assert_eq!(
        text(json!({"cells": ["ab", "cd"], "block": true}), 4, 4),
        "┌──┐\n│ab│\n│cd│\n└──┘"
    );
    // Wide characters take two cells.
    assert_eq!(
        text(
            json!({"cells": ["世a"], "styles": ["01"], "palette": [{}, {"bold": true}]}),
            4,
            1
        ),
        "世a"
    );
    assert!(
        error(json!({"cells": ["ab"], "styles": ["0z"], "palette": [{}]}))
            .contains("ui.styles[0][1] is 35, but the palette has 1 styles")
    );
    assert!(
        error(json!({"cells": ["ab"], "styles": ["0-"]}))
            .contains("ui.styles[0][1] must be a digit or a letter")
    );
    assert!(error(json!({"cells": [3]})).contains("ui.cells[0] must be a string"));
}
