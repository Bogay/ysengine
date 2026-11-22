use serde_json::json;
use ysc_host::Instance;

const SRC: &str = "!ys-0\n\ndefn helper(x):\n  y =: x * 2\n  inc: y\n\ndefn tick(n):\n  a =: helper(n)\n  b =: helper(a)\n  vector: a b\n";

#[test]
fn breakpoint_pauses_and_steps() {
    let mut i = Instance::new();
    i.eval(SRC).unwrap();
    let st = i.debug(&json!({"on": true, "breakpoints": [{"file": "ys", "line": 8}]}));
    assert_eq!(st["paused"], false);
    assert_eq!(i.call("tick", &[json!(1)]).unwrap(), json!([3, 7]));
    assert!(i.debug_paused());
    let st = i.debug_state();
    let stop = &st["stop"];
    assert_eq!((stop["line"].as_u64(), stop["hit"].as_bool()), (Some(8), Some(true)), "{st}");
    assert_eq!(stop["stack"][0]["name"], "tick");
    assert_eq!(stop["locals"][0], json!({"name": "n", "value": "1"}));
    // Into helper.
    let st = i.debug_step("into");
    assert_eq!(st["stop"]["line"], 4, "{st}");
    assert_eq!(st["stop"]["stack"][1]["line"], 8);
    // Out: back in tick, at the next line.
    let st = i.debug_step("out");
    assert_eq!(st["stop"]["line"], 9, "{st}");
    assert_eq!(st["stop"]["locals"][1], json!({"name": "a", "value": "3"}));
    assert_eq!(i.debug_value("a", &json!([])), Some(json!(3)));
    // Over helper: line 10.
    let st = i.debug_step("over");
    assert_eq!(st["stop"]["line"], 10, "{st}");
    let st = i.debug_step("back");
    assert_eq!(st["stop"]["line"], 9, "{st}");
    // Continue: no breakpoint left, so the game resumes.
    let st = i.debug_step("continue");
    assert_eq!(st["paused"], false);
    // A step past the end stops at the start of the next call.
    i.call("tick", &[json!(1)]).unwrap();
    assert!(i.debug_paused());
    let mut st = i.debug_step("over");
    while st["paused"] == true {
        st = i.debug_step("over");
    }
    i.debug(&json!({"breakpoints": []}));
    i.call("tick", &[json!(1)]).unwrap();
    let st = i.debug_state();
    assert_eq!(st["stop"]["line"], 8, "break at the start of the next tick: {st}");
    i.debug_step("continue");
    i.call("tick", &[json!(1)]).unwrap();
    assert!(!i.debug_paused());
    i.debug(&json!({"on": false}));
    assert_eq!(i.debug_state(), json!({"on": false, "paused": false}));
}

#[test]
fn places_map_game_files() {
    let mut i = Instance::new();
    i.eval(SRC).unwrap();
    // As if SRC's lines 3.. were main.ys lines 2.. (one header line).
    i.debug(&json!({"on": true, "places": [["ys", "main.ys", 3, 8, 1]],
        "breakpoints": [{"file": "main.ys", "line": 3}]}));
    i.call("tick", &[json!(1)]).unwrap();
    let st = i.debug_state();
    assert_eq!((st["stop"]["file"].as_str(), st["stop"]["line"].as_u64()), (Some("main.ys"), Some(3)), "{st}");
}

#[test]
fn a_call_while_paused_keeps_the_recording() {
    // The engine still draws (calls view) while a tick is paused: a stop in
    // that call must not replace the recording being stepped through.
    let mut i = Instance::new();
    i.eval(SRC).unwrap();
    i.debug(&json!({"on": true, "breakpoints": [{"file": "ys", "line": 8}]}));
    i.call("tick", &[json!(1)]).unwrap();
    let st = i.debug_step("over");
    assert_eq!(st["stop"]["line"], 9, "{st}");
    i.call("tick", &[json!(5)]).unwrap();
    let st = i.debug_state();
    assert_eq!(st["stop"]["line"], 9, "{st}");
    assert_eq!(st["stop"]["locals"][0], json!({"name": "n", "value": "1"}), "{st}");
}
