//! What a game needs to answer keys and the mouse: areas, states, tui/hit,
//! tui/row and the paragraph's cursor.

use gay_plugin::NativePlugin;
use gay_tui::Tui;
use serde_json::{Value as Json, json};
use gay_ys::eval::{Flow, R};
use gay_ys::value::{Value, from_json, to_json};

fn call(name: &str, args: &[Value]) -> R<Value> {
    let f = Tui.functions().iter().find(|f| f.name == name).unwrap();
    (f.f)(args)
}

fn ok(r: R<Value>) -> Value {
    match r {
        Ok(v) => v,
        Err(Flow::Throw(t)) => panic!("{}", gay_ys::core::ex_message(&t.value)),
        Err(Flow::Recur) => panic!("recur"),
    }
}

fn msg(r: R<Value>) -> String {
    match r {
        Err(Flow::Throw(t)) => gay_ys::core::ex_message(&t.value),
        _ => panic!("expected an error"),
    }
}

fn tui(ui: Json, opts: Json) -> Value {
    ok(call("tui/draw", &[from_json(&ui), from_json(&opts)]))
}

fn j(v: &Value) -> Json {
    to_json(v)
}

/// tui/hit at the middle of a cell (cells of 8 x 10 px, the grid at 100, 50).
fn hit(r: &Value, col: i32, row: i32) -> Json {
    j(&ok(call("tui/hit", &[r.clone(), Value::Float(100.0 + col as f64 * 8.0 + 4.0), Value::Float(50.0 + row as f64 * 10.0 + 5.0)])))
}

fn row_at(r: &Value, id: &str, col: i32, row: i32) -> Json {
    j(&ok(call("tui/row", &[r.clone(), Value::str(id), Value::Float(100.0 + col as f64 * 8.0 + 4.0), Value::Float(50.0 + row as f64 * 10.0 + 5.0)])))
}

const OPTS: fn(u16, u16) -> Json = |cols, rows| json!({"cols": cols, "rows": rows, "cell": [8, 10], "size": 1, "x": 100, "y": 50});

fn ui() -> Json {
    json!({"id": "root", "rows": [3, "fill"], "children": [
        {"id": "top", "paragraph": "hi", "block": true},
        {"id": "main", "cols": [10, "fill"], "children": [
            {"id": "items", "list": ["a", "b", ["c", "c2"], "d", "e", "f"], "selected": 5, "block": true},
            {"id": "jobs", "table": [["x", "1"], {"cells": ["y", "2"], "height": 2}, ["z", "3"]], "header": ["name", "n"], "block": true}
        ]},
        {"id": "popup", "paragraph": "!", "area": [12, 4, 6, 3], "block": true}
    ]})
}

#[test]
fn areas_and_states() {
    let r = tui(ui(), OPTS(20, 10));
    let r = j(&r);
    assert_eq!(r["areas"]["root"], json!([0, 0, 20, 10]));
    assert_eq!(r["areas"]["top"], json!([0, 0, 20, 3]));
    assert_eq!(r["areas"]["items"], json!([0, 3, 10, 7]));
    assert_eq!(r["areas"]["jobs"], json!([10, 3, 10, 7]));
    assert_eq!(r["areas"]["popup"], json!([12, 4, 6, 3]));
    assert_eq!((r["x"].as_f64(), r["y"].as_f64()), (Some(100.0), Some(50.0)));
    // The list scrolled to keep item 5 in its 5 rows: c is two lines.
    let items = &r["states"]["items"];
    assert_eq!(items["selected"], 5);
    assert_eq!(items["offset"], 2);
    assert_eq!(items["rows"], json!([[2, 1, 4, 8, 2], [3, 1, 6, 8, 1], [4, 1, 7, 8, 1], [5, 1, 8, 8, 1]]));
    // The table's rows start under its header.
    let jobs = &r["states"]["jobs"];
    assert_eq!(jobs["offset"], 0);
    assert_eq!(jobs["selected"], Json::Null);
    assert_eq!(jobs["rows"], json!([[0, 11, 5, 8, 1], [1, 11, 6, 8, 2], [2, 11, 8, 8, 1]]));
    // A row past the bottom is cut to what shows.
    let t = j(&tui(json!({"id": "t", "table": [["a"], {"cells": ["b"], "height": 3}]}), OPTS(2, 3)));
    assert_eq!(t["states"]["t"]["rows"], json!([[0, 0, 0, 2, 1], [1, 0, 1, 2, 2]]));
}

#[test]
fn hits_innermost_first_and_popups_cover() {
    let r = tui(ui(), OPTS(20, 10));
    assert_eq!(hit(&r, 1, 1), json!({"cell": [1, 1], "ids": ["top", "root"]}));
    assert_eq!(hit(&r, 2, 6), json!({"cell": [2, 6], "ids": ["items", "main", "root"]}));
    // The popup is over jobs: only the popup is hit there.
    assert_eq!(hit(&r, 13, 5), json!({"cell": [13, 5], "ids": ["popup"]}));
    assert_eq!(hit(&r, 11, 5)["ids"], json!(["jobs", "main", "root"]));
    // Off the grid, or before it.
    assert_eq!(hit(&r, 20, 0), Json::Null);
    assert_eq!(hit(&r, -1, 0), Json::Null);
}

#[test]
fn rows_under_the_mouse() {
    let r = tui(ui(), OPTS(20, 10));
    assert_eq!(row_at(&r, "items", 2, 4), json!(2));
    assert_eq!(row_at(&r, "items", 2, 5), json!(2), "c's second line");
    assert_eq!(row_at(&r, "items", 2, 8), json!(5));
    assert_eq!(row_at(&r, "items", 0, 8), Json::Null, "the border");
    assert_eq!(row_at(&r, "items", 2, 9), Json::Null, "the bottom border");
    assert_eq!(row_at(&r, "jobs", 11, 4), Json::Null, "the header");
    assert_eq!(row_at(&r, "jobs", 11, 7), json!(1));
    assert!(msg(call("tui/row", &[r.clone(), Value::str("nope"), Value::Int(0), Value::Int(0)])).contains("no list or table with id string \"nope\""));
    // A list drawn bottom to top fills from the bottom.
    let r = tui(json!({"id": "l", "list": ["a", "b"], "direction": "bottom-to-top"}), OPTS(4, 4));
    assert_eq!(j(&r)["states"]["l"]["rows"], json!([[0, 0, 3, 4, 1], [1, 0, 2, 4, 1]]));
}

#[test]
fn ids_are_unique() {
    let e = msg(call("tui/draw", &[from_json(&json!({"rows": [1, 1], "children": [{"id": "a", "paragraph": ""}, {"id": "a", "paragraph": ""}]})), from_json(&OPTS(4, 2))]));
    assert!(e.contains("children[1].id: string \"a\" is the id of another node too"), "{e}");
}

#[test]
fn paragraph_cursor() {
    let cursor = |p: Json| j(&tui(p, OPTS(10, 4)))["cursor"].clone();
    assert_eq!(cursor(json!({"paragraph": "hello", "cursor": 2})), json!([2, 0]));
    assert_eq!(cursor(json!({"paragraph": "hello", "cursor": 2, "block": true})), json!([3, 1]));
    // A newline counts as one; past the end is the end of the last line.
    assert_eq!(cursor(json!({"paragraph": "ab\ncde", "cursor": 4})), json!([1, 1]));
    assert_eq!(cursor(json!({"paragraph": "ab\ncde", "cursor": 99})), json!([3, 1]));
    // Wide characters are two cells; alignment and scroll move it.
    assert_eq!(cursor(json!({"paragraph": "漢字x", "cursor": 2})), json!([4, 0]));
    assert_eq!(cursor(json!({"paragraph": "abcd", "cursor": 4, "align": "right"})), Json::Null, "just past the right edge: hidden");
    assert_eq!(cursor(json!({"paragraph": "abcd", "cursor": 3, "align": "right"})), json!([9, 0]));
    assert_eq!(cursor(json!({"paragraph": "abcd", "cursor": 0, "align": "center"})), json!([3, 0]));
    assert_eq!(cursor(json!({"paragraph": "abcdefghijkl", "cursor": 12, "scroll": [0, 4]})), json!([8, 0]));
    assert_eq!(cursor(json!({"paragraph": "a\nb", "cursor": 0, "scroll": 1})), Json::Null, "scrolled away");
    assert_eq!(cursor(json!({"paragraph": "a"})), Json::Null);
    // A popup over the cursor hides it; one elsewhere doesn't.
    let field = |area: Json| json!({"rows": [1, "fill"], "children": [{"paragraph": "ab", "cursor": 1}, {"paragraph": "!", "area": area}]});
    assert_eq!(cursor(field(json!([0, 0, 4, 2]))), Json::Null);
    assert_eq!(cursor(field(json!([4, 1, 4, 2]))), json!([1, 0]));
    let e = msg(call("tui/draw", &[from_json(&json!({"paragraph": "a", "cursor": 0, "wrap": true})), from_json(&OPTS(4, 2))]));
    assert!(e.contains("cursor can't go with wrap"), "{e}");
    // scroll: cursor keeps the cursor in the box, counting cells: a CJK
    // note scrolls twice as fast as an ASCII one.
    assert_eq!(cursor(json!({"paragraph": "abc", "cursor": 3, "scroll": "cursor"})), json!([3, 0]), "fits: no scroll");
    assert_eq!(cursor(json!({"paragraph": "abcdefghijkl", "cursor": 12, "scroll": "cursor"})), json!([9, 0]));
    assert_eq!(cursor(json!({"paragraph": "漢字漢字漢字", "cursor": 6, "scroll": "cursor"})), json!([8, 0]), "not half a character");
    assert_eq!(cursor(json!({"paragraph": "漢字漢字漢字", "cursor": 6, "scroll": "cursor", "block": true})), json!([7, 1]));
    assert_eq!(cursor(json!({"paragraph": "1\n2\n3\n4\n5\n6", "cursor": 10, "scroll": "cursor"})), json!([0, 3]), "rows too");
    let e = msg(call("tui/draw", &[from_json(&json!({"paragraph": "a", "scroll": "cursor"})), from_json(&OPTS(4, 2))]));
    assert!(e.contains("scroll: cursor needs a cursor"), "{e}");
}
