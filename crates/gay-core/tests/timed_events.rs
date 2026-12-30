//! The cases of tests/input/events.json on the desktop: each is a list of
//! events with their times, given to [`Input`] as the window gives them
//! (crates/gay/src/app/events.rs), and what each update of the game then gets as
//! its input. The browser runs the same cases (web/timed-events.test.mjs).

use gay_core::input::Input;
use serde_json::{Map, Value, json};
use std::time::Duration;

/// The parts of an update's input the cases compare, without what is empty.
fn row(i: &Value) -> Value {
    let names = |k: &str| i[k].as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ");
    let touch = |t: &Value| {
        let mut r = vec![t["id"].clone(), t["x"].clone(), t["y"].clone()];
        r.extend(["pressed", "released"].iter().filter(|k| t[**k] == true).map(|k| json!(k)));
        Value::Array(r)
    };
    let m = &i["mouse"];
    let all = json!({
        "keys": names("keys"), "pressed": names("pressed"), "released": names("released"), "repeated": names("repeated"),
        "press-times": i.get("press-times").unwrap_or(&json!("")),
        "text": i["text"], "mouse": [m["x"], m["y"]], "motion": [m["dx"], m["dy"]], "clicks": m["clicks"], "wheel": m["wheel"],
        "touches": i["touches"].as_array().unwrap().iter().map(touch).collect::<Vec<_>>(),
    });
    let zero = |v: &Value| v.as_f64() == Some(0.0);
    let empty = |v: &Value| v == "" || zero(v) || v.as_array().is_some_and(|a| a.iter().all(zero));
    Value::Object(all.as_object().unwrap().iter().filter(|(_, v)| !empty(v)).map(|(k, v)| (k.clone(), whole(v))).collect::<Map<_, _>>())
}

/// 10.0 as 10, as the case file writes it.
fn whole(v: &Value) -> Value {
    match v {
        Value::Array(a) => a.iter().map(whole).collect(),
        Value::Number(n) if n.as_f64().is_some_and(|f| f.fract() == 0.0) => json!(n.as_f64().unwrap() as i64),
        v => v.clone(),
    }
}

fn run(case: &Value) -> Value {
    let mut input = Input::default();
    let turns = case["tick-rate"] == 0;
    let mut updates = Vec::new();
    for e in case["events"].as_array().unwrap() {
        let now = Duration::from_millis(e[0].as_u64().unwrap());
        let s = || e[2].as_str().unwrap().to_string();
        let n = |i: usize| e[i].as_f64().unwrap() as f32;
        let finger = || e[2].as_u64().unwrap();
        match e[1].as_str().unwrap() {
            what @ ("down" | "repeat") => {
                if s().len() == 1 {
                    input.type_text(&s());
                }
                input.key_press(s(), what == "repeat", turns, now);
            }
            "up" => input.key(s(), false, now),
            "mouse" => input.move_mouse(n(2), n(3)),
            what @ ("press" | "release") => input.mouse_button(&format!("mouse-{}", s()), what == "press", now),
            "wheel" => input.scroll(n(2), n(3)),
            "touch" => input.touch(finger(), "start", n(3), n(4), now),
            "drag" => input.touch(finger(), "move", n(3), n(4), now),
            "lift" => input.touch(finger(), "end", n(3), n(4), now),
            "blur" => input.release_all(),
            "update" => {
                input.tick_at = e.get(2).map(|ms| Duration::from_millis(ms.as_u64().unwrap()));
                updates.push(row(&input.to_json(0.0, 0)));
                input.clear_edges();
            }
            other => panic!("no such event: {other}"),
        }
    }
    Value::Array(updates)
}

#[test]
#[allow(clippy::disallowed_methods, reason = "this repo's own case file")]
fn each_update_gets_the_input_the_cases_say() {
    let cases: Value = serde_json::from_str(include_str!("../../../tests/input/events.json")).unwrap();
    let wrong: Vec<String> = cases
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c, run(c)))
        .filter(|(c, got)| *got != c["updates"])
        .map(|(c, got)| format!("{}\n  got  {got}\n  want {}", c["name"], c["updates"]))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
