//! tui-buffer and tui-text on whole uis: what lands in the grid, the errors
//! a bad ui gets, and that no ui at all can make it panic.

use gay_plugin::NativePlugin;
use gay_tui::Tui;
use proptest::prelude::*;
use serde_json::{Value as Json, json};
use ysc::eval::{Flow, R};
use ysc::value::{Value, from_json, pr_str};

fn call(name: &str, args: &[Value]) -> R<Value> {
    let f = Tui.functions().iter().find(|f| f.name == name).unwrap();
    (f.f)(args)
}

fn message(e: Flow) -> String {
    match e {
        Flow::Throw(t) => ysc::core::ex_message(&t.value),
        Flow::Recur => "recur".into(),
    }
}

fn buffer(ui: Json, opts: Json) -> R<Value> {
    call("tui-buffer", &[from_json(&ui), from_json(&opts)])
}

/// The grid's text, as tui-text gives it.
fn text(ui: Json, cols: u16, rows: u16) -> String {
    let g = buffer(ui, json!({"cols": cols, "rows": rows}))
        .unwrap_or_else(|e| panic!("{}", message(e)));
    match &call("tui-text", &[g]).unwrap_or_else(|e| panic!("{}", message(e))) {
        Value::Str(s) => s.to_string(),
        other => panic!("tui-text gave {}", pr_str(other)),
    }
}

fn error(ui: Json) -> String {
    match buffer(ui, json!({"cols": 20, "rows": 5})) {
        Ok(_) => panic!("expected an error"),
        Err(e) => message(e),
    }
}

fn get<'a>(g: &'a Value, k: &str) -> &'a Value {
    let Value::Map(m) = g else {
        panic!("not a map")
    };
    m.get(&Value::str(k)).unwrap()
}

#[test]
fn a_bordered_paragraph() {
    let t = text(
        json!({"paragraph": "hello", "block": {"borders": "all", "title": "Hi"}}),
        12,
        3,
    );
    assert_eq!(t, "┌Hi────────┐\n│hello     │\n└──────────┘");
}

#[test]
fn rows_and_cols() {
    let ui = json!({
        "rows": [1, "fill"],
        "children": [
            {"paragraph": "top", "align": "center"},
            {"cols": ["50%", "fill"], "children": [
                {"list": ["a", "b", "c"], "selected": 1, "symbol": "> "},
                {"block": {"borders": ["left"], "border-type": "double"}}
            ]}
        ]
    });
    let t = text(ui, 10, 4);
    assert_eq!(t, "    top\n  a  ║\n> b  ║\n  c  ║");
}

#[test]
fn rounded_blocks_padding_and_wrap() {
    let ui = json!({"paragraph": "one two three", "wrap": true,
                    "block": {"borders": "all", "border-type": "rounded", "padding": [1, 0]}});
    assert_eq!(
        text(ui, 9, 5),
        "╭───────╮\n│ one   │\n│ two   │\n│ three │\n╰───────╯"
    );
}

#[test]
fn styled_spans_and_colours() {
    let ui =
        json!({"paragraph": [[["HP ", {"bold": true}], ["42", {"fg": "green", "bg": "#102030"}]]]});
    let g = buffer(
        ui,
        json!({"cols": 5, "rows": 1, "fg": "#ffffff", "bg": "black"}),
    )
    .ok()
    .unwrap();
    let ints = |k: &str| match get(&g, k) {
        Value::Vec(v) => v
            .iter()
            .map(|x| if let Value::Int(i) = x { *i } else { panic!() })
            .collect::<Vec<_>>(),
        _ => panic!(),
    };
    // reset is opts' fg and bg; names go through the palette.
    assert_eq!(
        ints("fg"),
        vec![0xffffff, 0xffffff, 0xffffff, 0x13a10e, 0x13a10e]
    );
    assert_eq!(
        ints("bg"),
        vec![0x0c0c0c, 0x0c0c0c, 0x0c0c0c, 0x102030, 0x102030]
    );
    // bold is ratatui's modifier bit 1.
    assert_eq!(ints("mods"), vec![1, 1, 1, 0, 0]);
    assert_eq!(get(&g, "cursor"), &Value::Nil);
    assert_eq!(pr_str(get(&g, "cell")), "[16.0 16.0]");
}

#[test]
fn wide_characters_fill_two_cells() {
    let g = buffer(
        json!({"paragraph": "a世界b"}),
        json!({"cols": 8, "rows": 1}),
    )
    .ok()
    .unwrap();
    assert_eq!(pr_str(get(&g, "lines")), "[\"a世界b  \"]");
    // Each line is cols wide on screen however many chars it has.
    assert_eq!(text(json!({"paragraph": "漢字"}), 3, 1), "漢");
}

#[test]
fn popups_draw_last_where_area_says() {
    let ui = json!({
        "rows": ["fill"],
        "children": [{"paragraph": "xxxxxxxxxx\nxxxxxxxxxx\nxxxxxxxxxx"}],
    });
    let mut with_popup = ui.clone();
    with_popup["children"] = json!([{"paragraph": "xxxxxxxxxx\nxxxxxxxxxx\nxxxxxxxxxx"}]);
    let ui = json!({"rows": [3, 0], "children": [
        {"paragraph": "xxxxxxxxxx\nxxxxxxxxxx\nxxxxxxxxxx"},
        // Placed with area: drawn after the rest, over it, in no slot.
        {"clear": true, "area": [2, 0, 5, 3], "block": {"borders": "all"}},
        // nil past the sizes is nothing.
        null
    ]});
    assert_eq!(text(ui, 10, 3), "xx┌───┐xxx\nxx│   │xxx\nxx└───┘xxx");
    // A placed node blanks its area first.
    let ui = json!({"rows": [3], "children": [
        {"paragraph": "xxxxxxxxxx\nxxxxxxxxxx\nxxxxxxxxxx"},
        {"paragraph": "hi", "area": [2, 1, 4, 1]}
    ]});
    assert_eq!(text(ui, 10, 3), "xxxxxxxxxx\nxxhi  xxxx\nxxxxxxxxxx");
    let ui = json!({"rows": [3, 0], "children": [
        {"paragraph": "xxxxxxxxxx\nxxxxxxxxxx\nxxxxxxxxxx"},
        {"clear": true, "area": [2, 0, 5, 3], "block": {"borders": "all"}}
    ]});
    assert_eq!(text(ui, 10, 3), "xx┌───┐xxx\nxx│   │xxx\nxx└───┘xxx");
    // An area past the grid is cut to it.
    let ui = json!({"paragraph": "hi", "area": [8, 2, 50, 50]});
    assert_eq!(text(ui, 10, 3), "\n\n        hi");
}

#[test]
fn nil_nodes_and_fields_are_left_out() {
    let ui =
        json!({"rows": [1, 1], "children": [null, {"paragraph": "b", "block": null, "id": null}]});
    assert_eq!(text(ui, 3, 2), "\nb");
}

#[test]
fn errors_say_where() {
    let e = error(json!({"rows": [1], "children": [{"list": ["a"], "highlight": {"fg": "redd"}}]}));
    assert!(
        e.starts_with("tui-buffer: ui.children[0].highlight.fg must be a colour"),
        "{e}"
    );
    let e = error(json!({"paragraph": "a", "colour": "red"}));
    assert!(e.contains("ui: a node has no key `colour`"), "{e}");
    let e = error(json!({"paragraph": "a", "list": []}));
    assert!(e.contains("a node is one thing, but this one has"), "{e}");
    let e = error(json!({"rows": [1], "children": [{}, {}]}));
    assert!(e.contains("2 children to place but 1 sizes in rows"), "{e}");
    let e = error(json!({"cols": ["40 percent"]}));
    assert!(e.contains("ui.cols[0] must be a size"), "{e}");
    let e = error(json!({"paragraph": "a", "block": {"borders": "around"}}));
    assert!(
        e.contains("ui.block.borders must be one of all, none"),
        "{e}"
    );
    let e = error(json!({"cols": ["1/0"]}));
    assert!(e.contains("ui.cols[0] must be a size"), "{e}");
    let e = error(json!({"list": ["a"], "selected": -1}));
    assert!(e.contains("ui.selected must be 0 or more"), "{e}");
    let e = error(json!("hello"));
    assert!(e.contains("ui: a node must be a map"), "{e}");
    let e = match call("tui-text", &[from_json(&json!({"cols": 1}))]) {
        Err(e) => message(e),
        Ok(_) => panic!(),
    };
    assert!(e.contains("tui-text: want a grid from tui-buffer"), "{e}");
}

#[test]
fn deep_nesting_is_an_error_not_a_crash() {
    let mut ui = json!({"paragraph": "x"});
    for _ in 0..100 {
        ui = json!({"rows": ["fill"], "children": [ui]});
    }
    assert!(error(ui).contains("nest more than 64 deep"));
}

#[test]
fn constraints() {
    let kids: Vec<Json> = ["a", "b", "c", "d", "e", "f"]
        .iter()
        .map(|s| json!({"paragraph": s}))
        .collect();
    let ui = json!({"cols": [2, "1/4", "min 1", "max 1", "fill 2", "25%"], "children": kids});
    let t = text(ui, 16, 1);
    assert_eq!(
        t.chars().filter(|c| c.is_alphabetic()).collect::<String>(),
        "abcdef",
        "{t}"
    );
}

// ---------------------------------------------------------------- no panics

/// Random uis, mostly right and sometimes wrong: none may panic, whatever
/// the sizes, numbers and nesting.
fn node() -> impl Strategy<Value = Json> {
    let num = prop_oneof![
        Just(json!(0)),
        Just(json!(1e9)),
        Just(json!(3)),
        Just(json!(2.5)),
        Just(json!(65536))
    ];
    let size = prop_oneof![
        num.clone(),
        Just(json!("fill")),
        Just(json!("50%")),
        Just(json!("1/3")),
        Just(json!("min 3")),
        Just(json!("max 99999"))
    ];
    let txt = prop_oneof![
        Just(json!("hi")),
        Just(json!("世界\twide\u{200b}\n\u{301}x")),
        Just(json!(["a", ["b", {"fg": "red"}]])),
        Just(json!(""))
    ];
    let block = prop_oneof![
        Just(json!(true)),
        Just(json!({"borders": "all", "padding": 70000, "title": "t"})),
        Just(json!({"borders": ["top", "left"], "border-type": "quadrant-outside"}))
    ];
    let area = prop::collection::vec(num.clone(), 4).prop_map(Json::from);
    let kinds = prop_oneof![
        Just("paragraph"),
        Just("list"),
        Just("clear"),
        Just("block"),
        Just("table"),
        Just("tabs"),
        Just("gauge"),
        Just("line-gauge"),
        Just("sparkline"),
        Just("bar-chart"),
        Just("chart"),
        Just("canvas"),
        Just("scrollbar"),
        Just("cells"),
    ];
    let leaf = (kinds, txt.clone(), prop::option::of(block.clone()), prop::option::of(area.clone()), num.clone(), num.clone())
        .prop_map(|(k, t, b, a, n1, n2)| {
            let mut m = serde_json::Map::new();
            match k {
                "list" => {
                    m.insert("list".into(), json!([t.clone(), t]));
                    m.insert("selected".into(), n1);
                    m.insert("offset".into(), n2);
                    m.insert("id".into(), json!("list"));
                }
                "paragraph" => {
                    m.insert("paragraph".into(), t);
                    if n1 == json!(3) {
                        m.insert("cursor".into(), n2.clone());
                    } else {
                        m.insert("wrap".into(), json!(true));
                    }
                    m.insert("scroll".into(), json!([n1, n2]));
                }
                "clear" => {
                    m.insert("clear".into(), json!(true));
                }
                "table" => {
                    m.insert("table".into(), json!([[t.clone(), t.clone()], {"cells": [t.clone()], "height": n1.clone()}]));
                    m.insert("header".into(), json!([t.clone(), "h"]));
                    m.insert("widths".into(), json!([n1.clone(), "fill"]));
                    m.insert("selected".into(), n2.clone());
                    m.insert("offset".into(), n1);
                    m.insert("column-spacing".into(), n2);
                    m.insert("id".into(), json!("table"));
                }
                "tabs" => {
                    m.insert("tabs".into(), json!([t.clone(), "x", t]));
                    m.insert("selected".into(), n1);
                }
                "gauge" => {
                    m.insert("gauge".into(), n1);
                    m.insert("label".into(), json!("g"));
                    m.insert("unicode".into(), json!(true));
                }
                "line-gauge" => {
                    m.insert("line-gauge".into(), n1);
                }
                "sparkline" => {
                    m.insert("sparkline".into(), json!([n1.clone(), null, n2.clone(), 0]));
                    m.insert("max".into(), n2);
                }
                "bar-chart" => {
                    m.insert("bar-chart".into(), json!([[t.clone(), n1.clone()], {"value": n2.clone(), "label": "b"}]));
                    m.insert("bar-width".into(), n1);
                    m.insert("bar-gap".into(), n2);
                }
                "chart" => {
                    m.insert("chart".into(), json!([{"data": [[n1.clone(), n2.clone()], [0, 1e9], [-5, 3]], "type": "line", "name": t, "marker": "octant"}]));
                    m.insert("x-axis".into(), json!({"bounds": [0, 1], "labels": ["a", "b"], "title": "x"}));
                    m.insert("y-axis".into(), json!({"bounds": [-1e12, 1e12], "labels": ["lo", "mid", "hi"]}));
                }
                "canvas" => {
                    m.insert("canvas".into(), json!([{"line": [n1.clone(), 0, 1e9, n2.clone()]}, {"circle": [0, 0, n1.clone()]}, {"rect": [n2.clone(), 0, 1e9, n1.clone()]}, {"points": [[n1.clone(), n2.clone()]]}, {"label": t, "x": n1, "y": n2}]));
                    m.insert("marker".into(), json!("sextant"));
                }
                "cells" => {
                    m.insert("cells".into(), json!([t.clone(), "#.@", t]));
                    m.insert("styles".into(), json!(["01", [n1.clone(), 0, 1], null]));
                    m.insert("palette".into(), json!([{"fg": "red"}, {"bold": true}, {}, {}]));
                    m.insert("scroll".into(), json!([n2, n1]));
                }
                "scrollbar" => {
                    m.insert("scrollbar".into(), n1);
                    m.insert("length".into(), n2.clone());
                    m.insert("viewport".into(), n2);
                }
                _ => {
                    m.insert("block".into(), b.clone().unwrap_or(json!(true)));
                }
            }
            if let (Some(b), false) = (b, k == "block") {
                m.insert("block".into(), b);
            }
            if let Some(a) = a {
                m.insert("area".into(), a);
            }
            Json::Object(m)
        });
    leaf.prop_recursive(4, 32, 4, move |inner| {
        (
            prop::bool::ANY,
            prop::collection::vec((size.clone(), inner), 0..4),
            num.clone(),
            prop::option::of(block.clone()),
        )
            .prop_map(|(rows, kids, margin, b)| {
                let (sizes, children): (Vec<Json>, Vec<Json>) = kids.into_iter().unzip();
                let mut m = serde_json::Map::new();
                m.insert(if rows { "rows" } else { "cols" }.into(), Json::from(sizes));
                m.insert("children".into(), Json::from(children));
                m.insert("margin".into(), margin);
                m.insert("spacing".into(), json!(1));
                m.insert("flex".into(), json!("space-around"));
                if let Some(b) = b {
                    m.insert("block".into(), b);
                }
                Json::Object(m)
            })
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]
    #[test]
    fn no_ui_panics(ui in node(), cols in 1u16..90, rows in 1u16..40, x in -10.0..800.0f64, y in -10.0..400.0f64) {
        let _ = buffer(ui.clone(), json!({"cols": cols, "rows": rows}));
        // And what tui gives back works with tui-hit and tui-row.
        if let Ok(r) = call("tui", &[from_json(&ui), from_json(&json!({"cols": cols, "rows": rows}))]) {
            let (x, y) = (Value::Float(x), Value::Float(y));
            prop_assert!(call("tui-hit", &[r.clone(), x.clone(), y.clone()]).is_ok());
            for id in ["list", "table"] {
                let _ = call("tui-row", &[r.clone(), Value::str(id), x.clone(), y.clone()]);
            }
        }
    }
}
