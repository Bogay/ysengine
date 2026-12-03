//! tui and tui-view: the grid as draw commands.

use gay_plugin::NativePlugin;
use gay_tui::Tui;
use serde_json::{Value as Json, json};
use ysc::eval::{Flow, R};
use ysc::value::{Value, from_json, to_json};

fn call(name: &str, args: &[Value]) -> R<Value> {
    let f = Tui.functions().iter().find(|f| f.name == name).unwrap();
    (f.f)(args)
}

fn ok(r: R<Value>) -> Json {
    match r {
        Ok(v) => to_json(&v),
        Err(Flow::Throw(t)) => panic!("{}", ysc::core::ex_message(&t.value)),
        Err(Flow::Recur) => panic!("recur"),
    }
}

/// The commands inside tui's one group.
fn commands(ui: Json, opts: Json) -> Vec<Json> {
    let r = ok(call("tui", &[from_json(&ui), from_json(&opts)]));
    let view = r["view"].as_array().unwrap();
    assert_eq!(view.len(), 1, "one group");
    view[0]["group"].as_array().unwrap().clone()
}

fn texts(cmds: &[Json]) -> Vec<&Json> {
    cmds.iter().filter(|c| c.get("text").is_some()).collect()
}

#[test]
fn text_runs_one_command_per_look() {
    let ui = json!({"paragraph": [[["ab cd", {"fg": "red"}], ["ef", {"fg": "red", "bold": true}], "  g"]]});
    let cmds = commands(
        ui,
        json!({"cols": 12, "rows": 1, "cell": [8, 12], "size": 1, "x": 5, "y": 7}),
    );
    // The background first: the whole grid in the default colour.
    assert_eq!(
        cmds[0],
        json!({"rect": [0.0, 0.0, 96.0, 12.0], "color": "#0c0c0c"})
    );
    let t = texts(&cmds);
    assert_eq!(t.len(), 3, "{t:?}");
    // Runs carry their spaces, sit on their first cell and are centred in the cell's height.
    assert_eq!(
        t[0],
        &json!({"text": "ab cd", "x": 0.0, "y": 2.0, "size": 1.0, "color": "#c50f1f"})
    );
    assert_eq!(t[1]["text"], "ef");
    assert_eq!(t[1]["x"], 40.0);
    assert_eq!(t[1]["bold"], true);
    assert_eq!(t[2]["text"], "g");
    assert_eq!(t[2]["x"], 72.0);
    assert_eq!(t[2]["color"], "#cccccc");
    let r = ok(call(
        "tui",
        &[
            from_json(&json!({"paragraph": "x"})),
            from_json(&json!({"cols": 2, "rows": 1, "x": 5, "y": 7})),
        ],
    ));
    assert_eq!(
        (r["view"][0]["x"].as_f64(), r["view"][0]["y"].as_f64()),
        (Some(5.0), Some(7.0))
    );
    assert_eq!(r["cols"], 2);
    assert_eq!(r["cursor"], Json::Null);
}

#[test]
fn borders_are_shapes_not_text() {
    let cmds = commands(
        json!({"block": {"borders": "all"}}),
        json!({"cols": 3, "rows": 3, "cell": [8, 8], "size": 1}),
    );
    assert!(texts(&cmds).is_empty());
    let rects = cmds.iter().find(|c| c.get("rects").is_some()).unwrap();
    // Each side's arms join into one rect: the top and bottom from the
    // corners' middles, the sides between them.
    assert_eq!(
        rects["rects"],
        json!([
            3.5, 3.5, 17.0, 1.0, 3.5, 3.5, 1.0, 17.0, 19.5, 3.5, 1.0, 17.0, 3.5, 19.5, 17.0, 1.0
        ])
    );
    assert_eq!(
        rects["colors"],
        json!(["#cccccc", "#cccccc", "#cccccc", "#cccccc"])
    );
}

#[test]
fn backgrounds_are_runs() {
    let ui = json!({"paragraph": [[["ab", {"bg": "blue"}], " ", ["c", {"bg": "blue"}]]]});
    let cmds = commands(ui, json!({"cols": 5, "rows": 1, "cell": [8, 8], "size": 1}));
    let bg = &cmds[1];
    assert_eq!(
        bg["rects"],
        json!([0.0, 0.0, 16.0, 8.0, 24.0, 0.0, 8.0, 8.0])
    );
    assert_eq!(bg["colors"], json!(["#0037da", "#0037da"]));
}

#[test]
fn reversed_dim_hidden_and_blink() {
    let ui = json!({"paragraph": [[["r", {"reversed": true, "fg": "red"}], ["d", {"dim": true}], ["h", {"hidden": true}], ["b", {"blink": true}]]]});
    let opts = |t: f64| json!({"cols": 4, "rows": 1, "cell": [8, 8], "size": 1, "t": t});
    let cmds = commands(ui.clone(), opts(0.0));
    let t = texts(&cmds);
    // reversed swaps: red behind, the default background colour in front.
    assert_eq!(cmds[1]["colors"], json!(["#c50f1f"]));
    assert_eq!(
        (&t[0]["text"], &t[0]["color"]),
        (&json!("r"), &json!("#0c0c0c"))
    );
    assert_eq!(
        (&t[1]["text"], &t[1]["color"]),
        (&json!("d"), &json!("#cccccc80"))
    );
    assert_eq!(t[2]["text"], "b");
    assert_eq!(t.len(), 3, "hidden is not drawn");
    // Half a second later the blinking one is gone.
    assert_eq!(texts(&commands(ui, opts(0.6))).len(), 2);
}

#[test]
fn wide_and_other_characters_are_centred() {
    let opts = json!({"cols": 6, "rows": 1, "cell": [10, 20], "font": "mono", "wide-font": "cjk", "size": 18});
    let cmds = commands(json!({"paragraph": "a漢é"}), opts);
    let t = texts(&cmds);
    assert_eq!(
        t[0],
        &json!({"text": "a", "x": 0.0, "y": 0.0, "size": 18.0, "color": "#cccccc", "font": "mono"})
    );
    assert_eq!(
        t[1],
        &json!({"text": "漢", "x": 20.0, "y": 0.0, "size": 18.0, "color": "#cccccc", "font": "cjk", "align": "center"})
    );
    assert_eq!(
        t[2],
        &json!({"text": "é", "x": 35.0, "y": 0.0, "size": 18.0, "color": "#cccccc", "font": "mono", "align": "center"})
    );
    // The bitmap font has none of them: a hollow box of 4 rects each.
    let cmds = commands(
        json!({"paragraph": "漢é"}),
        json!({"cols": 4, "rows": 1, "cell": [8, 8], "size": 1}),
    );
    assert!(texts(&cmds).is_empty());
    assert_eq!(cmds[1]["colors"].as_array().unwrap().len(), 8);
}

#[test]
fn a_bitmap_font_not_a_cell_wide_is_drawn_cell_by_cell() {
    let cmds = commands(
        json!({"paragraph": "abc"}),
        json!({"cols": 3, "rows": 1, "cell": [10, 8], "size": 1}),
    );
    let t = texts(&cmds);
    assert_eq!(t.len(), 3);
    assert_eq!(
        (&t[1]["x"], &t[1]["align"]),
        (&json!(15.0), &json!("center"))
    );
}

#[test]
fn tui_view_draws_what_tui_does() {
    let ui = json!({"rows": [3, "fill"], "children": [
        {"paragraph": [["Hi ", {"fg": "light-green", "underline": true}], "漢字 ok"], "block": {"borders": "all", "border-type": "double"}},
        {"list": ["a", "b"], "selected": 1, "highlight": {"reversed": true}, "symbol": "> ", "block": {"borders": "all", "title": "▒ list ▒"}}
    ]});
    let opts = json!({"cols": 16, "rows": 7, "cell": [8, 12], "size": 1, "fg": "#eeeeee", "palette": ["#000000", "#110000", "#001100", "#111100", "#000011", "#110011", "#001111", "#aaaaaa", "#555555", "#ff0000", "#00ff00", "#ffff00", "#0000ff", "#ff00ff", "#00ffff", "#ffffff"]});
    let direct = ok(call("tui", &[from_json(&ui), from_json(&opts)]));
    let g = call("tui-buffer", &[from_json(&ui), from_json(&opts)])
        .ok()
        .unwrap();
    let via = ok(call("tui-view", &[g, from_json(&opts)]));
    assert_eq!(direct["view"], via);
    // tui-view takes no opts too: the grid's size and cell, default colours.
    let g = call(
        "tui-buffer",
        &[from_json(&ui), from_json(&json!({"cols": 16, "rows": 7}))],
    )
    .ok()
    .unwrap();
    let plain = ok(call("tui-view", &[g]));
    assert_eq!(
        plain[0]["group"][0]["rect"],
        json!([0.0, 0.0, 256.0, 112.0])
    );
}

#[test]
fn bad_grids() {
    let e = |g: Json| match call("tui-view", &[from_json(&g)]) {
        Err(Flow::Throw(t)) => ysc::core::ex_message(&t.value),
        _ => panic!("expected an error"),
    };
    assert!(e(json!({"cols": 2})).contains("tui-view: want a grid from tui-buffer"));
    let g = json!({"cols": 2, "rows": 1, "cell": [8, 8], "lines": ["ab"], "fg": [0], "bg": [0, 0], "mods": [0, 0]});
    assert!(e(g).contains("the grid's fg has 1 cells, not 2"));
    // Lines shorter or longer than the grid are padded or cut.
    let g = json!({"cols": 2, "rows": 2, "cell": [8, 8], "lines": ["abcdef"], "fg": [0, 0, 0, 0], "bg": [0, 0, 0, 0], "mods": [0, 0, 0, 0]});
    let v = ok(call("tui-view", &[from_json(&g)]));
    let cmds = v[0]["group"].as_array().unwrap();
    // (cells of 8 with the bitmap font at its default size 2: one command a cell)
    let t: Vec<&Json> = texts(cmds).into_iter().map(|t| &t["text"]).collect();
    assert_eq!(t, [&json!("a"), &json!("b")]);
}
